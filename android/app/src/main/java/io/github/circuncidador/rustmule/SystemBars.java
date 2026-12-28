package io.github.circuncidador.rustmule;

import android.app.Activity;
import android.content.res.Configuration;
import android.graphics.Color;
import android.os.Build;
import android.view.View;
import android.view.Window;

import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;

/**
 * Android 15 draws apps under the status bar and the gesture bar. The content
 * goes between them (and above the keyboard), and the bars take the page's
 * background colour, with dark or light icons to match.
 */
final class SystemBars {
    /** The web's --background in light and dark (frontend/src/index.css). */
    static final int LIGHT = 0xFFF9FAFA;
    static final int DARK = 0xFF0A1014;

    private SystemBars() {}

    /** Same behaviour on every version: draw behind the bars, pad the root. */
    @SuppressWarnings("deprecation")
    static void fit(Activity a, View root) {
        Window w = a.getWindow();
        WindowCompat.setDecorFitsSystemWindows(w, false);
        w.setStatusBarColor(Color.TRANSPARENT);
        w.setNavigationBarColor(Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 29) {
            // No grey scrim over the gesture bar: our colour shows instead.
            w.setNavigationBarContrastEnforced(false);
        }
        ViewCompat.setOnApplyWindowInsetsListener(root, (v, insets) -> {
            Insets i = insets.getInsets(WindowInsetsCompat.Type.systemBars()
                    | WindowInsetsCompat.Type.displayCutout()
                    | WindowInsetsCompat.Type.ime());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsetsCompat.CONSUMED;
        });
    }

    /** The colour behind the bars, and icons that read on it. */
    static void color(Activity a, View root, int color) {
        root.setBackgroundColor(color);
        boolean light = Color.luminance(color) > 0.5f;
        WindowInsetsControllerCompat c = WindowCompat.getInsetsController(a.getWindow(), root);
        c.setAppearanceLightStatusBars(light);
        c.setAppearanceLightNavigationBars(light);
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
