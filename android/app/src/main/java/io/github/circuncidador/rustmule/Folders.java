package io.github.circuncidador.rustmule;

import android.Manifest;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;

import java.io.File;
import java.io.IOException;

/**
 * Where finished downloads go. By default Download/rustmule, where every file
 * manager, gallery and player sees them; that needs "all files access"
 * (Android 11+) or the storage permission (Android 8–10). Without it, the
 * app's own folder in Android/data, which needs no permission but which
 * Android hides from most apps.
 *
 * rustmuled works with plain paths (and confines itself to the folder with
 * cap-std), so a folder chosen with the system picker is turned into its path.
 */
final class Folders {
    private static final String PREFS = "folders";
    private static final String KEY_DOWNLOADS = "downloads";
    /** Stored for "the app's own folder": putString(key, null) would remove
     *  the key, and the app would ask again on every start. */
    private static final String PRIVATE = "";

    private Folders() {}

    private static SharedPreferences prefs(Context c) {
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /** Download/rustmule on the phone's own storage. */
    static File publicDefault() {
        return new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "rustmule");
    }

    /** The app's own folder (no permission needed). */
    static File privateFolder(Context c) {
        File files = c.getExternalFilesDir(null) != null ? c.getExternalFilesDir(null) : c.getFilesDir();
        return new File(files, "incoming");
    }

    /** Temp files always stay in the app's own storage. */
    static File temp(Context c) {
        File files = c.getExternalFilesDir(null) != null ? c.getExternalFilesDir(null) : c.getFilesDir();
        return new File(files, "temp");
    }

    /** Whether the user has picked a folder (or the private one) yet. */
    static boolean chosen(Context c) {
        return prefs(c).contains(KEY_DOWNLOADS);
    }

    /** The folder chosen, or null for the app's own. */
    static String chosenPath(Context c) {
        String path = prefs(c).getString(KEY_DOWNLOADS, null);
        return path == null || path.isEmpty() ? null : path;
    }

    static void choose(Context c, File folder) {
        prefs(c).edit().putString(KEY_DOWNLOADS, folder.getAbsolutePath()).apply();
    }

    static void choosePrivate(Context c) {
        prefs(c).edit().putString(KEY_DOWNLOADS, PRIVATE).apply();
    }

    /**
     * The folder to use now: the chosen one if it can still be written (the
     * permission can be taken away, an SD card removed), else the app's own.
     */
    static File downloads(Context c) {
        try {
            String path = chosenPath(c);
            if (path != null && hasStorageAccess(c)) {
                File f = new File(path);
                if (writable(f)) {
                    return f;
                }
            }
        } catch (RuntimeException e) {
            android.util.Log.w("rustmule", "downloads folder", e);
        }
        return privateFolder(c);
    }

    /** "All files access" on Android 11+, the storage permission before. */
    static boolean hasStorageAccess(Context c) {
        if (Build.VERSION.SDK_INT >= 30) {
            return Environment.isExternalStorageManager();
        }
        return c.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED;
    }

    /** Creates the folder if needed and checks that a file can be written. */
    static boolean writable(File folder) {
        //noinspection ResultOfMethodCallIgnored
        folder.mkdirs();
        if (!folder.isDirectory()) {
            return false;
        }
        try {
            File probe = File.createTempFile(".rustmule", ".tmp", folder);
            return probe.delete();
        } catch (IOException | SecurityException e) {
            return false;
        }
    }

    /**
     * The path of a folder picked with ACTION_OPEN_DOCUMENT_TREE, or null.
     * Only the phone's storage and SD cards ("primary:Music/x",
     * "1A2B-3C4D:Pelis") have one.
     */
    static File fromTree(Uri tree) {
        if (tree == null || !"com.android.externalstorage.documents".equals(tree.getAuthority())) {
            return null;
        }
        String id = DocumentsContract.getTreeDocumentId(tree);
        int colon = id.indexOf(':');
        if (colon < 0) {
            return null;
        }
        String volume = id.substring(0, colon);
        String rest = id.substring(colon + 1);
        File root = "primary".equalsIgnoreCase(volume)
                ? Environment.getExternalStorageDirectory()
                : new File("/storage", volume);
        return rest.isEmpty() ? root : new File(root, rest);
    }

    /** How a person would say where it is. */
    static String describe(File folder) {
        String path = folder.getAbsolutePath();
        String internal = Environment.getExternalStorageDirectory().getAbsolutePath();
        if (path.equals(internal)) {
            return "Memoria interna";
        }
        if (path.startsWith(internal + "/")) {
            return "Memoria interna › " + path.substring(internal.length() + 1).replace("/", " › ");
        }
        if (path.startsWith("/storage/")) {
            String[] parts = path.substring("/storage/".length()).split("/", 2);
            return parts.length > 1 ? "Tarjeta SD › " + parts[1].replace("/", " › ") : "Tarjeta SD";
        }
        return path;
    }
}
