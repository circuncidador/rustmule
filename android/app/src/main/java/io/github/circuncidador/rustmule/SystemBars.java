package io.github.circuncidador.rustmule;

import android.app.Activity;
import android.content.res.Configuration;
import android.graphics.Color;
import android.os.Build;
import android.util.Log;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

/**
 * Android 15 draws apps under the status bar and the gesture bar. There the
 * content goes between them (and above the keyboard); on older versions the
 * system already does that. Everywhere the bars take the page's background
 * colour, with dark or light icons to match.
 *
 * Only the platform's own API (no androidx), and nothing here may close the
 * app: it is cosmetic, so any failure is logged and ignored.
 */
final class SystemBars {
    private static final String TAG = "rustmule";

    /** The web's --background in light and dark (frontend/src/index.css). */
    static final int LIGHT = 0xFFF9FAFA;
    static final int DARK = 0xFF0A1014;

    private SystemBars() {}

    /** Pads `root` by the bars and the keyboard where the app draws under them. */
    static void fit(Activity a, View root) {
        if (Build.VERSION.SDK_INT < 35) {
            return;
        }
        try {
            root.setOnApplyWindowInsetsListener((v, insets) -> {
                android.graphics.Insets i = insets.getInsets(WindowInsets.Type.systemBars()
                        | WindowInsets.Type.displayCutout()
                        | WindowInsets.Type.ime());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            });
        } catch (RuntimeException e) {
            Log.w(TAG, "system bars: insets", e);
        }
    }

    /** The colour behind the bars, and icons that read on it. */
    @SuppressWarnings("deprecation")
    static void color(Activity a, View root, int color) {
        try {
            root.setBackgroundColor(color);
            Window w = a.getWindow();
            View decor = w.getDecorView();
            if (Build.VERSION.SDK_INT < 35) {
                // Ignored (and transparent) from Android 15 on.
                w.setStatusBarColor(color);
                w.setNavigationBarColor(color);
            }
            boolean light = Color.luminance(color) > 0.5f;
            if (Build.VERSION.SDK_INT >= 30) {
                WindowInsetsController c = decor.getWindowInsetsController();
                if (c != null) {
                    int both = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                    c.setSystemBarsAppearance(light ? both : 0, both);
                }
            } else {
                int flags = decor.getSystemUiVisibility();
                int lightFlags = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                decor.setSystemUiVisibility(light ? flags | lightFlags : flags & ~lightFlags);
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "system bars: colour", e);
        }
    }

    /** Until the page says otherwise: the web follows the system's theme. */
    static int forSystemTheme(Activity a) {
        int night = a.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        return night == Configuration.UI_MODE_NIGHT_YES ? DARK : LIGHT;
    }

    /** "#rrggbb" from the page, or null. */
    static Integer parse(String hex) {
        if (hex == null || !hex.matches("#[0-9a-fA-F]{6}")) {
            return null;
        }
        return 0xFF000000 | Integer.parseInt(hex.substring(1), 16);
    }
}
