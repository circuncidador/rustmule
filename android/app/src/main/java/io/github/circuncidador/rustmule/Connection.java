package io.github.circuncidador.rustmule;

import android.content.Context;
import android.content.SharedPreferences;
import android.net.Uri;

/**
 * Where the app gets rustmule from: this phone (the full app, rustmuled runs
 * here) or a rustmule on a computer, used as a remote web interface.
 */
final class Connection {
    static final String LOCAL = "local";
    static final String REMOTE = "remote";

    private static final String PREFS = "connection";
    private static final String KEY_MODE = "mode";
    private static final String KEY_URL = "url";

    private Connection() {}

    private static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /** LOCAL, REMOTE, or null if the user has not chosen yet. */
    static String mode(Context c) {
        return prefs(c).getString(KEY_MODE, null);
    }

    static String remoteUrl(Context c) {
        return prefs(c).getString(KEY_URL, "");
    }

    static void useLocal(Context c) {
        prefs(c).edit().putString(KEY_MODE, LOCAL).apply();
    }

    static void useRemote(Context c, String url) {
        prefs(c).edit().putString(KEY_MODE, REMOTE).putString(KEY_URL, url).apply();
    }

    /**
     * What the user typed, as a base URL ("http://host:port"), or null if it
     * cannot be one. "192.168.1.20:18080" gets "http://"; paths, queries and
     * the trailing slash are dropped.
     */
    static String normalize(String typed) {
        String t = typed == null ? "" : typed.trim();
        if (t.isEmpty()) {
            return null;
        }
        if (!t.contains("://")) {
            t = "http://" + t;
        }
        Uri u = Uri.parse(t);
        String scheme = u.getScheme();
        String host = u.getHost();
        if (host == null || host.isEmpty()
                || !("http".equalsIgnoreCase(scheme) || "https".equalsIgnoreCase(scheme))) {
            return null;
        }
        String base = scheme.toLowerCase() + "://" + host;
        if (u.getPort() != -1) {
            base += ":" + u.getPort();
        }
        return base;
    }
}
