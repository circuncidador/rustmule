package io.github.circuncidador.rustmule;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.DownloadManager;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Environment;
import android.os.Looper;
import android.util.Log;
import android.webkit.JavascriptInterface;
import android.webkit.MimeTypeMap;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.Toast;

import androidx.core.content.FileProvider;
import androidx.webkit.WebViewAssetLoader;

import java.io.File;
import java.io.IOException;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLDecoder;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/**
 * Local mode: shows the same web UI as the Docker image, bundled in the APK,
 * and points it at the rustmuled the service runs on this phone.
 *
 * Remote mode: opens the web interface of a rustmule on a computer, as a
 * browser would. Nothing runs on the phone and the page gets no bridge.
 */
public class MainActivity extends Activity {
    private static final String START_URL = RustmuleService.WEB_ORIGIN + "/web/index.html";
    private static final int PICK_FILE = 1;

    private WebView web;
    /** Holds the WebView between the system bars, painted like the page. */
    private FrameLayout root;
    /** Port of the rustmuled the page was loaded for. */
    private int loadedPort;
    private ValueCallback<Uri[]> pendingUpload;
    private final Handler main = new Handler(Looper.getMainLooper());
    /** Base URL of the computer's rustmule, or null in local mode. */
    private String remote;
    /** Files being saved from the computer (remote mode), opened when done. */
    private final Set<Long> downloading = new HashSet<>();
    private BroadcastReceiver downloadDone;
    /** An ed2k:// link the app was opened with, until the page is loaded.
     *  Static: it survives the trip through the first-run screen. */
    private static String pendingLink;
    /** Whether the page is up, so a new link can go straight to it. */
    private boolean pageLoaded;

    /** What the page reads to find the API, and the few things only the app
     *  can do (see frontend/src/lib/api.ts). Only given to the bundled page. */
    public class Bridge {
        @JavascriptInterface
        public String apiUrl() {
            return "http://127.0.0.1:" + RustmuleService.apiPort;
        }

        @JavascriptInterface
        public String token() {
            return RustmuleService.apiToken;
        }

        /** Where finished downloads are, as a person would say it. */
        @JavascriptInterface
        public String downloadsDir() {
            File dir = RustmuleService.downloadsDir;
            return dir == null ? "" : Folders.describe(dir);
        }

        /** The app's settings: connection and downloads folder. */
        @JavascriptInterface
        public void openAppSettings() {
            main.post(() -> startActivity(new Intent(MainActivity.this, SetupActivity.class)));
        }

        /** The page's background ("#rrggbb"), for the system bars. */
        @JavascriptInterface
        public void setSystemBarsColor(String hex) {
            Integer color = SystemBars.parse(hex);
            if (color != null) {
                main.post(() -> paintBars(color));
            }
        }

        /** Opens a finished download with the app that handles its type. */
        @JavascriptInterface
        public void openFile(String name) {
            main.post(() -> openDownloaded(name));
        }
    }

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        takeLink(getIntent());
        // It closed last time: show why, before starting anything again.
        if (RustmuleApp.lastCrash(this) != null) {
            startActivity(new Intent(this, CrashActivity.class));
            finish();
            return;
        }
        String mode = Connection.mode(this);
        if (mode == null) {
            startActivity(new Intent(this, SetupActivity.class));
            finish();
            return;
        }
        if (Connection.REMOTE.equals(mode)) {
            remote = Connection.remoteUrl(this);
            createWebView(false);
            loading("Conectando con " + remote + "…");
            waitForRemote();
            return;
        }

        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
        startForegroundService(new Intent(this, RustmuleService.class));
        createWebView(true);
        loading("Arrancando rustmule…");
        waitForBackend(0);
    }

    /** The WebView; with the bridge and the bundled UI only in local mode. */
    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    private void createWebView(final boolean local) {
        // The web UI is served from the APK's assets under a https origin.
        final WebViewAssetLoader assets = new WebViewAssetLoader.Builder()
                .addPathHandler("/web/", new WebViewAssetLoader.AssetsPathHandler(this))
                .build();

        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        if (local) {
            // The page (https, local assets) talks to http://127.0.0.1.
            s.setMixedContentMode(WebSettings.MIXED_CONTENT_ALWAYS_ALLOW);
            // Never for a remote page: the bridge hands out this phone's token.
            web.addJavascriptInterface(new Bridge(), "rustmuleAndroid");
        } else {
            // So the computer's web knows to ask for files as downloads, which
            // a WebView can only hand to the download manager.
            s.setUserAgentString(s.getUserAgentString() + " rustmule-app");
            web.setDownloadListener((dlUrl, userAgent, disposition, mimetype, length) ->
                    saveFromRemote(dlUrl, disposition, mimetype));
            watchRemoteDownloads();
        }

        web.setWebViewClient(new WebViewClient() {
            /** The web engine died (it runs apart): reopen the page instead of
             *  letting Android close the whole app. */
            @Override
            public boolean onRenderProcessGone(WebView view, android.webkit.RenderProcessGoneDetail detail) {
                Log.w("rustmule", "WebView renderer gone, crashed=" + detail.didCrash());
                recreate();
                return true;
            }

            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                return local ? assets.shouldInterceptRequest(request.getUrl()) : null;
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri url = request.getUrl();
                String host = url.getHost();
                if (local ? "appassets.androidplatform.net".equals(host)
                        : host != null && host.equals(Uri.parse(remote).getHost())) {
                    return false;
                }
                // Anything else (links in the README, ed2k pages…) opens outside.
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, url));
                } catch (Exception ignored) {
                    // No app for it.
                }
                return true;
            }
        });

        // <input type="file"> (server.met, nodes.dat).
        web.setWebChromeClient(new WebChromeClient() {
            @Override
            public boolean onShowFileChooser(
                    WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
                if (pendingUpload != null) {
                    pendingUpload.onReceiveValue(null);
                }
                pendingUpload = callback;
                try {
                    startActivityForResult(params.createIntent(), PICK_FILE);
                } catch (Exception e) {
                    pendingUpload = null;
                    return false;
                }
                return true;
            }
        });

        root = new FrameLayout(this);
        root.addView(web, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        SystemBars.fit(this, root);
        paintBars(SystemBars.forSystemTheme(this));
        setContentView(root);
    }

    private void paintBars(int color) {
        if (root == null) {
            return;
        }
        SystemBars.color(this, root, color);
        // No white flash between pages in dark mode.
        web.setBackgroundColor(color);
    }

    private void loading(String message) {
        // base64: with plain text, loadData takes the "#" of entities such as
        // &#8230; for the start of a URL fragment and cuts the page there.
        String html = "<html><head><meta charset='utf-8'></head>"
                + "<body style='font-family:sans-serif;display:flex;height:100vh;margin:0;padding:1em;"
                + "box-sizing:border-box;align-items:center;justify-content:center;text-align:center;color:#555'>"
                + android.text.Html.escapeHtml(message) + "</body></html>";
        web.loadData(
                android.util.Base64.encodeToString(
                        html.getBytes(java.nio.charset.StandardCharsets.UTF_8), android.util.Base64.NO_WRAP),
                "text/html; charset=utf-8",
                "base64");
    }

    /** Opens the computer's rustmule once it answers; offers to retry or to
     *  change the address if it does not. A 401 counts as an answer: the page
     *  asks for the password itself. */
    private void waitForRemote() {
        final String base = remote;
        new Thread(() -> {
            boolean up = false;
            try {
                HttpURLConnection c = (HttpURLConnection) new URL(base + "/api/health").openConnection();
                c.setConnectTimeout(4000);
                c.setReadTimeout(4000);
                int code = c.getResponseCode();
                up = code == 200 || code == 401;
                c.disconnect();
            } catch (Exception ignored) {
                // Not reachable.
            }
            final boolean ready = up;
            main.post(() -> {
                if (isFinishing()) {
                    return;
                }
                if (ready) {
                    web.loadUrl(withLink(base + "/"));
                    pageLoaded = true;
                    return;
                }
                loading("No se puede conectar con " + base);
                new AlertDialog.Builder(this)
                        .setTitle("No se puede conectar")
                        .setMessage("No responde " + base + ".\n\nComprueba que en el ordenador está abierto "
                                + "«rustmule para el movil» y que el móvil está en la misma wifi.")
                        .setPositiveButton("Reintentar", (d, w) -> {
                            loading("Conectando con " + base + "…");
                            waitForRemote();
                        })
                        .setNegativeButton("Cambiar conexión", (d, w) -> {
                            startActivity(new Intent(this, SetupActivity.class));
                            finish();
                        })
                        .setCancelable(false)
                        .show();
            });
        }, "rustmule-remote").start();
    }

    /** Loads the UI once rustmuled answers (up to about 30 s). */
    private void waitForBackend(final int attempt) {
        new Thread(() -> {
            boolean up = false;
            int port = RustmuleService.apiPort;
            if (port != 0) {
                try {
                    HttpURLConnection c = (HttpURLConnection)
                            new URL("http://127.0.0.1:" + port + "/api/health").openConnection();
                    c.setConnectTimeout(1000);
                    c.setReadTimeout(1000);
                    c.setRequestProperty("Authorization", "Bearer " + RustmuleService.apiToken);
                    up = c.getResponseCode() == 200;
                    c.disconnect();
                } catch (Exception ignored) {
                    // Not listening yet.
                }
            }
            final boolean ready = up;
            main.post(() -> {
                if (ready) {
                    loadedPort = port;
                    web.loadUrl(withLink(START_URL));
                    pageLoaded = true;
                } else if (attempt < 60) {
                    main.postDelayed(() -> waitForBackend(attempt + 1), 500);
                } else {
                    loading("rustmule no ha arrancado. Ciérralo desde la notificación y vuelve a abrirlo.");
                }
            });
        }, "rustmule-wait").start();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        // Already open (singleTask): load the page again with the link.
        if (takeLink(intent) && pageLoaded && web != null) {
            web.loadUrl(withLink(remote != null ? remote + "/" : START_URL));
        }
    }

    /** Keeps an ed2k:// link from `intent`, if it brings one. */
    private static boolean takeLink(Intent intent) {
        Uri data = intent == null ? null : intent.getData();
        if (data == null || !"ed2k".equalsIgnoreCase(data.getScheme())) {
            return false;
        }
        pendingLink = data.toString();
        return true;
    }

    /** `url` with the pending link for the page to add (lib/links.ts). */
    private static String withLink(String url) {
        String link = pendingLink;
        pendingLink = null;
        if (link == null) {
            return url;
        }
        return url + (url.contains("?") ? "&" : "?") + "ed2k=" + Uri.encode(link);
    }

    /** A file in the downloads folder, by its name there, with another app. */
    private void openDownloaded(String name) {
        File dir = RustmuleService.downloadsDir;
        if (dir == null || name == null || name.isEmpty() || name.contains("/") || name.startsWith(".")) {
            return;
        }
        File file = new File(dir, name);
        try {
            // Nothing outside the folder, whatever the name says.
            if (!file.getCanonicalFile().getParentFile().equals(dir.getCanonicalFile()) || !file.isFile()) {
                toast("Ese archivo ya no está en la carpeta de descargas");
                return;
            }
        } catch (IOException e) {
            return;
        }
        String mime = mimeOf(name);
        if ("application/vnd.android.package-archive".equals(mime)) {
            toast("Para instalar una APK, ábrela desde tu gestor de archivos");
            return;
        }
        Uri uri = FileProvider.getUriForFile(this, getPackageName() + ".files", file);
        view(uri, mime);
    }

    private void view(Uri uri, String mime) {
        Intent i = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, mime)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            // Android asks which app the first time, unless one is the default.
            startActivity(i);
        } catch (ActivityNotFoundException e) {
            toast("No hay ninguna app para abrir este tipo de archivo");
        }
    }

    private static String mimeOf(String name) {
        int dot = name.lastIndexOf('.');
        String ext = dot < 0 ? "" : name.substring(dot + 1).toLowerCase(Locale.ROOT);
        String mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        return mime != null ? mime : "*/*";
    }

    /**
     * Remote mode: a file of the computer's rustmule, saved to this phone's
     * Download/rustmule with the system's download manager (which shows its
     * progress) and opened when it finishes.
     */
    private void saveFromRemote(String url, String contentDisposition, String mime) {
        Uri uri = Uri.parse(url);
        if (remote == null || uri.getHost() == null || !uri.getHost().equals(Uri.parse(remote).getHost())) {
            return;
        }
        String name = fileName(contentDisposition);
        if (name == null) {
            name = android.webkit.URLUtil.guessFileName(url, contentDisposition, mime);
        }
        DownloadManager dm = getSystemService(DownloadManager.class);
        DownloadManager.Request r = new DownloadManager.Request(uri)
                .setTitle(name)
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED);
        String type = mimeOf(name);
        if (!"*/*".equals(type)) {
            r.setMimeType(type);
        }
        // Before Android 10 the public Download folder needs the storage
        // permission; without it, the app's own folder.
        boolean shared = Build.VERSION.SDK_INT >= 29 || Folders.hasStorageAccess(this);
        if (shared) {
            r.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, "rustmule/" + name);
        } else {
            r.setDestinationInExternalFilesDir(this, Environment.DIRECTORY_DOWNLOADS, name);
        }
        downloading.add(dm.enqueue(r));
        toast(shared ? "Descargando «" + name + "» en Descargas › rustmule" : "Descargando «" + name + "»");
    }

    /** `filename*=UTF-8''…` (what rustmuled sends), without any folder. */
    static String fileName(String contentDisposition) {
        if (contentDisposition == null) {
            return null;
        }
        int i = contentDisposition.indexOf("filename*=UTF-8''");
        if (i < 0) {
            return null;
        }
        String enc = contentDisposition.substring(i + "filename*=UTF-8''".length());
        int end = enc.indexOf(';');
        if (end >= 0) {
            enc = enc.substring(0, end);
        }
        String name;
        try {
            // The String/String form: the Charset one needs Android 13.
            name = URLDecoder.decode(enc.trim().replace("+", "%2B"), "UTF-8");
        } catch (java.io.UnsupportedEncodingException | IllegalArgumentException e) {
            return null;
        }
        name = name.replace('/', '_').replace('\\', '_');
        return name.isEmpty() || name.startsWith(".") ? null : name;
    }

    private void watchRemoteDownloads() {
        downloadDone = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                long id = intent.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1);
                if (!downloading.remove(id)) {
                    return;
                }
                DownloadManager dm = getSystemService(DownloadManager.class);
                Uri uri = dm.getUriForDownloadedFile(id);
                if (uri == null) {
                    toast("No se pudo descargar el archivo");
                    return;
                }
                String mime = dm.getMimeTypeForDownloadedFile(id);
                view(uri, mime != null ? mime : "*/*");
            }
        };
        IntentFilter filter = new IntentFilter(DownloadManager.ACTION_DOWNLOAD_COMPLETE);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(downloadDone, filter, Context.RECEIVER_EXPORTED);
        } else {
            registerReceiver(downloadDone, filter);
        }
    }

    private void toast(String s) {
        Toast.makeText(this, s, Toast.LENGTH_LONG).show();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == PICK_FILE && pendingUpload != null) {
            pendingUpload.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(resultCode, data));
            pendingUpload = null;
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        // Closed from the notification, or restarted on another port: start
        // it again if needed and reload the page against the new one.
        if (remote == null && loadedPort != 0 && RustmuleService.apiPort != loadedPort) {
            loadedPort = 0;
            startForegroundService(new Intent(this, RustmuleService.class));
            waitForBackend(0);
        }
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) {
            web.goBack();
        } else {
            // rustmule keeps running in the background.
            moveTaskToBack(true);
        }
    }

    @Override
    protected void onDestroy() {
        if (downloadDone != null) {
            unregisterReceiver(downloadDone);
        }
        if (web != null) {
            web.destroy();
        }
        super.onDestroy();
    }
}
