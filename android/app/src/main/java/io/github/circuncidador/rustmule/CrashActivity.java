package io.github.circuncidador.rustmule;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Typeface;
import android.os.Bundle;
import android.util.TypedValue;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

/**
 * Shown instead of the app after a crash, with the error to send to whoever
 * maintains rustmule. Nothing else starts until the user goes on.
 */
public class CrashActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        final String report = RustmuleApp.lastCrash(this);
        int pad = dp(20);

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(pad, pad * 2, pad, pad);

        TextView title = new TextView(this);
        title.setText("rustmule se cerró por un error");
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        col.addView(title);

        TextView help = new TextView(this);
        help.setText("Para que se pueda arreglar, envía este informe a quien te pasó la app o ábrelo como "
                + "un issue en github.com/circuncidador/rustmule. No lleva nada tuyo: solo la versión, "
                + "el modelo del móvil y dónde falló.");
        help.setPadding(0, dp(8), 0, dp(8));
        col.addView(help);

        Button share = new Button(this);
        share.setText("Compartir informe");
        share.setOnClickListener(v -> startActivity(Intent.createChooser(
                new Intent(Intent.ACTION_SEND)
                        .setType("text/plain")
                        .putExtra(Intent.EXTRA_SUBJECT, "rustmule se cierra en Android")
                        .putExtra(Intent.EXTRA_TEXT, report == null ? "" : report),
                "Enviar informe")));
        col.addView(share);

        Button copy = new Button(this);
        copy.setText("Copiar informe");
        copy.setOnClickListener(v -> {
            ClipboardManager cm = getSystemService(ClipboardManager.class);
            if (cm != null) {
                cm.setPrimaryClip(ClipData.newPlainText("rustmule", report == null ? "" : report));
                Toast.makeText(this, "Copiado", Toast.LENGTH_SHORT).show();
            }
        });
        col.addView(copy);

        Button go = new Button(this);
        go.setText("Volver a abrir rustmule");
        go.setOnClickListener(v -> {
            RustmuleApp.forgetCrash(this);
            startActivity(new Intent(this, MainActivity.class)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK));
            finish();
        });
        col.addView(go);

        TextView text = new TextView(this);
        text.setText(report == null ? "" : report);
        text.setTextIsSelectable(true);
        text.setTypeface(Typeface.MONOSPACE);
        text.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        text.setPadding(0, dp(16), 0, 0);
        col.addView(text);

        ScrollView scroll = new ScrollView(this);
        scroll.addView(col);
        SystemBars.fit(this, scroll);
        SystemBars.color(this, scroll, 0xFFFFFFFF);
        setContentView(scroll);
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
