package io.github.circuncidador.rustmule;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.webkit.JavascriptInterface;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import androidx.webkit.WebViewAssetLoader;

import java.net.HttpURLConnection;
import java.net.URL;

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
    /** Port of the rustmuled the page was loaded for. */
    private int loadedPort;
    private ValueCallback<Uri[]> pendingUpload;
    private final Handler main = new Handler(Looper.getMainLooper());
    /** Base URL of the computer's rustmule, or null in local mode. */
    private String remote;

    /** What the page reads to find the API (see frontend/src/lib/api.ts). */
    public static class Bridge {
        @JavascriptInterface
        public String apiUrl() {
            return "http://127.0.0.1:" + RustmuleService.apiPort;
        }

        @JavascriptInterface
        public String token() {
            return RustmuleService.apiToken;
        }
    }

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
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
        }

        web.setWebViewClient(new WebViewClient() {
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

        setContentView(web);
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
                    web.loadUrl(base + "/");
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
                    web.loadUrl(START_URL);
                } else if (attempt < 60) {
                    main.postDelayed(() -> waitForBackend(attempt + 1), 500);
                } else {
                    loading("rustmule no ha arrancado. Ciérralo desde la notificación y vuelve a abrirlo.");
                }
            });
        }, "rustmule-wait").start();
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
        if (web != null) {
            web.destroy();
        }
        super.onDestroy();
    }
}
