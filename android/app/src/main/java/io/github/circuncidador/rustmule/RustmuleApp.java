package io.github.circuncidador.rustmule;

import android.app.Application;
import android.content.Context;
import android.os.Build;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.nio.charset.StandardCharsets;

/**
 * Keeps the error of a crash so that the next start can show it
 * (CrashActivity) and the user can send it: without a computer and a cable
 * there is no other way to see why the app closed.
 */
public class RustmuleApp extends Application {
    private static final String CRASH_FILE = "last-crash.txt";

    @Override
    public void onCreate() {
        super.onCreate();
        final Thread.UncaughtExceptionHandler previous = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((thread, error) -> {
            try {
                save(this, thread, error);
            } catch (Throwable ignored) {
                // Nothing else to do: the app is closing anyway.
            }
            if (previous != null) {
                previous.uncaughtException(thread, error);
            }
        });
    }

    private static void save(Context c, Thread thread, Throwable error) throws IOException {
        StringWriter trace = new StringWriter();
        error.printStackTrace(new PrintWriter(trace));
        String version = "?";
        try {
            version = c.getPackageManager().getPackageInfo(c.getPackageName(), 0).versionName;
        } catch (Exception ignored) {
            // Unknown.
        }
        String text = "rustmule " + version + "\n"
                + "Android " + Build.VERSION.RELEASE + " (API " + Build.VERSION.SDK_INT + "), "
                + Build.MANUFACTURER + " " + Build.MODEL + "\n"
                + "Hilo: " + thread.getName() + "\n\n"
                + trace;
        try (FileOutputStream out = new FileOutputStream(new File(c.getFilesDir(), CRASH_FILE))) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
        }
    }

    /** The saved error, or null. */
    static String lastCrash(Context c) {
        File f = new File(c.getFilesDir(), CRASH_FILE);
        if (!f.isFile()) {
            return null;
        }
        try {
            return new String(java.nio.file.Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8);
        } catch (IOException e) {
            return null;
        }
    }

    static void forgetCrash(Context c) {
        //noinspection ResultOfMethodCallIgnored
        new File(c.getFilesDir(), CRASH_FILE).delete();
    }
}
