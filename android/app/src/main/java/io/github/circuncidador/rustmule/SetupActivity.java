package io.github.circuncidador.rustmule;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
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
import android.widget.Toast;

import java.io.File;

/**
 * First screen, and the app's settings (the "Ajustes de rustmule" shortcut,
 * or «Cambiar» in the web's Configuración): run rustmule on this phone or
 * connect to the one on a computer, and where downloads go on the phone.
 */
public class SetupActivity extends Activity {
    private static final int PICK_TREE = 1;
    private static final int ASK_STORAGE = 2;

    private EditText url;
    private TextView error;
    private TextView folderLabel;

    /** Folder waiting for the storage permission, and whether to open the
     *  app in local mode once it is settled. */
    private File pendingFolder;
    private boolean pendingOpen;
    private boolean askedForAccess;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        int pad = dp(24);

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(pad, pad, pad, pad);

        boolean firstTime = Connection.mode(this) == null;
        TextView title = text(firstTime ? "¿Dónde está tu rustmule?" : "Ajustes de rustmule", 22);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        col.addView(title);
        col.addView(space(16));

        col.addView(text("En este móvil", 18));
        col.addView(text("rustmule entero funciona en el teléfono, sin ordenador. "
                + "Descarga y comparte aunque tengas la pantalla apagada (gasta batería y datos).", 14));
        Button local = new Button(this);
        local.setText("Usar en este móvil");
        local.setOnClickListener(v -> useLocal());
        col.addView(local);

        col.addView(space(8));
        col.addView(text("Las descargas se guardan en:", 14));
        folderLabel = text("", 15);
        folderLabel.setTypeface(Typeface.DEFAULT_BOLD);
        col.addView(folderLabel);
        Button folder = new Button(this);
        folder.setText("Cambiar carpeta");
        folder.setOnClickListener(v -> chooseFolder(false));
        col.addView(folder);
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
        col.addView(text("Puedes volver aquí cuando quieras manteniendo pulsado el icono de rustmule "
                + "→ «Ajustes de rustmule».", 13));

        ScrollView scroll = new ScrollView(this);
        scroll.addView(col);
        SystemBars.fit(this, scroll);
        SystemBars.color(this, scroll, 0xFFFFFFFF);
        setContentView(scroll);
        showFolder();
    }

    @Override
    protected void onResume() {
        super.onResume();
        // Back from the "all files access" screen.
        if (askedForAccess && Build.VERSION.SDK_INT >= 30) {
            askedForAccess = false;
            settlePending();
        }
        showFolder();
    }

    private void useLocal() {
        if (Folders.chosen(this)) {
            Connection.useLocal(this);
            open();
            return;
        }
        // First time: offer Download/rustmule, where downloads are easy to find.
        new AlertDialog.Builder(this)
                .setTitle("¿Dónde guardo las descargas?")
                .setMessage("Te recomiendo «Descargas › rustmule»: ahí las encuentras con el gestor de archivos, "
                        + "la galería o el reproductor.\n\nPara guardar ahí, Android pide que actives "
                        + "«Acceso a todos los archivos» para rustmule. rustmule solo escribe en la carpeta "
                        + "que elijas.")
                .setPositiveButton("Descargas › rustmule", (d, w) -> {
                    pendingOpen = true;
                    askFolder(Folders.publicDefault());
                })
                .setNegativeButton("Carpeta privada de la app", (d, w) -> {
                    Folders.choosePrivate(this);
                    Connection.useLocal(this);
                    open();
                })
                .show();
    }

    private void chooseFolder(boolean thenOpen) {
        String[] options = {
            "Descargas › rustmule (recomendado)",
            "Elegir otra carpeta…",
            "Carpeta privada de la app (difícil de encontrar)",
        };
        new AlertDialog.Builder(this)
                .setTitle("Carpeta de descargas")
                .setItems(options, (d, which) -> {
                    pendingOpen = thenOpen;
                    if (which == 0) {
                        askFolder(Folders.publicDefault());
                    } else if (which == 1) {
                        try {
                            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), PICK_TREE);
                        } catch (ActivityNotFoundException e) {
                            toast("Este móvil no deja elegir carpetas");
                        }
                    } else {
                        Folders.choosePrivate(this);
                        applied();
                    }
                })
                .show();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != PICK_TREE || resultCode != RESULT_OK || data == null) {
            return;
        }
        File folder = Folders.fromTree(data.getData());
        if (folder == null) {
            toast("Elige una carpeta de la memoria del teléfono o de la tarjeta SD");
            return;
        }
        askFolder(folder);
    }

    /** Uses `folder` once rustmule may write there, asking for it if needed. */
    private void askFolder(File folder) {
        pendingFolder = folder;
        if (Folders.hasStorageAccess(this)) {
            settlePending();
            return;
        }
        if (Build.VERSION.SDK_INT >= 30) {
            askedForAccess = true;
            Intent i = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                    Uri.parse("package:" + getPackageName()));
            try {
                startActivity(i);
            } catch (ActivityNotFoundException e) {
                startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
            }
            toast("Activa «Permitir acceso para gestionar todos los archivos» y vuelve atrás");
        } else {
            requestPermissions(new String[] {Manifest.permission.WRITE_EXTERNAL_STORAGE}, ASK_STORAGE);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (requestCode == ASK_STORAGE) {
            settlePending();
        }
    }

    private void settlePending() {
        File folder = pendingFolder;
        pendingFolder = null;
        if (folder == null) {
            return;
        }
        if (Folders.hasStorageAccess(this) && Folders.writable(folder)) {
            Folders.choose(this, folder);
            applied();
        } else {
            if (!Folders.chosen(this)) {
                Folders.choosePrivate(this);
            }
            toast(Folders.hasStorageAccess(this)
                    ? "No se puede escribir en esa carpeta"
                    : "Sin ese permiso, las descargas siguen en la carpeta privada de la app");
            applied();
        }
    }

    /** The folder changed (or was settled): rustmuled starts again with it. */
    private void applied() {
        showFolder();
        RustmuleService.restartIfRunning(this);
        if (pendingOpen) {
            pendingOpen = false;
            Connection.useLocal(this);
            open();
        }
    }

    private void showFolder() {
        if (folderLabel != null) {
            folderLabel.setText(Folders.describe(Folders.downloads(this)));
        }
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

    private void toast(String s) {
        Toast.makeText(this, s, Toast.LENGTH_LONG).show();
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
