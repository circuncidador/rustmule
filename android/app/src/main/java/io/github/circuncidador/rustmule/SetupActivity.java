package io.github.circuncidador.rustmule;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Typeface;
import android.os.Bundle;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

/**
 * First screen, and the "Cambiar conexión" shortcut: run rustmule on this
 * phone, or connect to the one on a computer.
 */
public class SetupActivity extends Activity {
    private EditText url;
    private TextView error;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        int pad = dp(24);

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(pad, pad, pad, pad);

        TextView title = text("¿Dónde está tu rustmule?", 22);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        col.addView(title);
        col.addView(space(16));

        col.addView(text("En este móvil", 18));
        col.addView(text("rustmule entero funciona en el teléfono, sin ordenador. "
                + "Descarga y comparte aunque tengas la pantalla apagada (gasta batería y datos).", 14));
        Button local = new Button(this);
        local.setText("Usar en este móvil");
        local.setOnClickListener(v -> {
            Connection.useLocal(this);
            open();
        });
        col.addView(local);
        col.addView(space(28));

        col.addView(text("En mi ordenador", 18));
        col.addView(text("El móvil solo sirve de mando: las descargas se hacen en el ordenador. "
                + "Abre en el ordenador «rustmule para el movil» y escribe aquí la dirección que te muestra.", 14));
        url = new EditText(this);
        url.setHint("http://192.168.1.20:18080");
        url.setSingleLine(true);
        url.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        url.setImeOptions(EditorInfo.IME_ACTION_GO);
        url.setText(Connection.remoteUrl(this));
        url.setOnEditorActionListener((v, actionId, event) -> {
            connectRemote();
            return true;
        });
        col.addView(url);
        error = text("", 14);
        error.setTextColor(0xFFC62828);
        error.setVisibility(View.GONE);
        col.addView(error);
        Button remote = new Button(this);
        remote.setText("Conectar a mi ordenador");
        remote.setOnClickListener(v -> connectRemote());
        col.addView(remote);
        col.addView(space(20));
        col.addView(text("Puedes cambiarlo cuando quieras manteniendo pulsado el icono de rustmule "
                + "→ «Cambiar conexión».", 13));

        ScrollView scroll = new ScrollView(this);
        scroll.addView(col);
        setContentView(scroll);
    }

    private void connectRemote() {
        String base = Connection.normalize(url.getText().toString());
        if (base == null) {
            error.setText("Escribe una dirección como http://192.168.1.20:18080");
            error.setVisibility(View.VISIBLE);
            return;
        }
        Connection.useRemote(this, base);
        // The phone is only a remote: rustmuled does not need to run here.
        stopService(new Intent(this, RustmuleService.class));
        open();
    }

    private void open() {
        startActivity(new Intent(this, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK));
        finish();
    }

    private TextView text(String s, int sp) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setGravity(Gravity.START);
        t.setPadding(0, dp(4), 0, dp(4));
        return t;
    }

    private View space(int heightDp) {
        View v = new View(this);
        v.setLayoutParams(new LinearLayout.LayoutParams(1, dp(heightDp)));
        return v;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
