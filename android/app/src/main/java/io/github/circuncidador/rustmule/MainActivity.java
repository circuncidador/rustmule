package io.github.circuncidador.rustmule;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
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
 * Shows the same web UI as the Docker image, bundled in the APK, and points
 * it at the rustmuled the service runs on this phone.
 */
public class MainActivity extends Activity {
    private static final String START_URL = RustmuleService.WEB_ORIGIN + "/web/index.html";
    private static final int PICK_FILE = 1;

    private WebView web;
    /** Port of the rustmuled the page was loaded for. */
    private int loadedPort;
    private ValueCallback<Uri[]> pendingUpload;
    private final Handler main = new Handler(Looper.getMainLooper());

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
        if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        }
        startForegroundService(new Intent(this, RustmuleService.class));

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
        // The page (https, local assets) talks to http://127.0.0.1.
        s.setMixedContentMode(WebSettings.MIXED_CONTENT_ALWAYS_ALLOW);
        web.addJavascriptInterface(new Bridge(), "rustmuleAndroid");

        web.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                return assets.shouldInterceptRequest(request.getUrl());
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri url = request.getUrl();
                if ("appassets.androidplatform.net".equals(url.getHost())) {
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

        web.loadData(
                "<html><body style='font-family:sans-serif;display:flex;height:100vh;margin:0;"
                        + "align-items:center;justify-content:center;color:#555'>Arrancando rustmule…</body></html>",
                "text/html; charset=utf-8",
                "utf-8");
        setContentView(web);
        waitForBackend(0);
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
                    web.loadData(
                            "<html><body style='font-family:sans-serif;padding:2em;color:#555'>"
                                    + "rustmule no ha arrancado. Ciérralo desde la notificación y vuelve a abrirlo.</body></html>",
                            "text/html; charset=utf-8",
                            "utf-8");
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
        if (loadedPort != 0 && RustmuleService.apiPort != loadedPort) {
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
