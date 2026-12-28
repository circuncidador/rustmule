package io.github.circuncidador.rustmule;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

import java.io.File;
import java.io.IOException;
import java.net.ServerSocket;
import java.security.SecureRandom;
import java.util.Map;
import java.util.concurrent.TimeUnit;

/**
 * Runs the same rustmuled binary as the Docker image, built for Android and
 * shipped as librustmuled.so, as a foreground service so it keeps going with
 * the screen off.
 *
 * The API listens on 127.0.0.1 only, on a random port, and asks for a random
 * token on every start: any other app on the phone can reach 127.0.0.1, so
 * without the token it could control rustmule.
 */
public class RustmuleService extends Service {
    static final String ACTION_STOP = "io.github.circuncidador.rustmule.STOP";
    /** Start rustmuled again (the downloads folder changed). */
    static final String ACTION_RESTART = "io.github.circuncidador.rustmule.RESTART";
    private static final String TAG = "rustmule";
    private static final String CHANNEL = "rustmule";
    private static final int NOTIFICATION = 1;
    /** The page the WebView shows, allowed to call the API. */
    static final String WEB_ORIGIN = "https://appassets.androidplatform.net";

    /** Set while rustmuled runs; read by MainActivity. */
    static volatile int apiPort;
    /** Folder this run of rustmuled saves finished downloads in. */
    static volatile java.io.File downloadsDir;
    static volatile String apiToken = "";

    private volatile Process process;
    private volatile boolean stopping;
    private PowerManager.WakeLock wakeLock;

    @Override
    public void onCreate() {
        super.onCreate();
        NotificationManager nm = getSystemService(NotificationManager.class);
        NotificationChannel channel =
                new NotificationChannel(CHANNEL, "rustmule en marcha", NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("Aviso fijo mientras rustmule descarga y sube en segundo plano");
        nm.createNotificationChannel(channel);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            stopSelf();
            return START_NOT_STICKY;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            int type = Build.VERSION.SDK_INT >= 34 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE : 0;
            startForeground(NOTIFICATION, notification(), type);
        } else {
            startForeground(NOTIFICATION, notification());
        }
        if (intent != null && ACTION_RESTART.equals(intent.getAction()) && process != null) {
            restart();
        } else if (process == null) {
            try {
                start();
            } catch (IOException e) {
                Log.e(TAG, "cannot start rustmuled", e);
                stopSelf();
            }
        }
        return START_STICKY;
    }

    private void start() throws IOException {
        File bin = new File(getApplicationInfo().nativeLibraryDir, "librustmuled.so");
        // Configuration in private storage; temp files in the app's own
        // folder; finished downloads where the user chose (Folders). Moving
        // across disks falls back to a copy in rustmuled.
        File config = new File(getFilesDir(), "config");
        File incoming = Folders.downloads(this);
        File temp = Folders.temp(this);
        for (File d : new File[] {config, incoming, temp}) {
            //noinspection ResultOfMethodCallIgnored
            d.mkdirs();
        }

        int port = freePort();
        String token = randomToken();

        ProcessBuilder pb = new ProcessBuilder(bin.getAbsolutePath());
        Map<String, String> env = pb.environment();
        env.put("RUSTMULE_DATA_DIR", config.getAbsolutePath());
        env.put("RUSTMULE_INCOMING_DIR", incoming.getAbsolutePath());
        env.put("RUSTMULE_TEMP_DIR", temp.getAbsolutePath());
        env.put("RUSTMULE_API_ADDR", "127.0.0.1:" + port);
        env.put("RUSTMULE_API_TOKEN", token);
        env.put("RUSTMULE_CORS_ORIGIN", WEB_ORIGIN);
        env.put("RUST_LOG", "info");
        env.put("HOME", getFilesDir().getAbsolutePath());
        // The log of the last run, kept for problems (in private storage).
        File log = new File(getFilesDir(), "rustmuled.log");
        File old = new File(getFilesDir(), "rustmuled.old.log");
        //noinspection ResultOfMethodCallIgnored
        log.renameTo(old);
        pb.redirectErrorStream(true);
        pb.redirectOutput(log);

        process = pb.start();
        downloadsDir = incoming;
        apiPort = port;
        apiToken = token;
        acquireWakeLock();

        final Process p = process;
        Thread watcher = new Thread(() -> {
            try {
                int code = p.waitFor();
                // Not when we stopped it, nor an old one after a restart.
                if (!stopping && process == p) {
                    Log.w(TAG, "rustmuled exited with code " + code);
                    stopSelf();
                }
            } catch (InterruptedException ignored) {
                // Service is going away.
            }
        }, "rustmuled-watcher");
        watcher.setDaemon(true);
        watcher.start();
    }

    /**
     * Stops rustmuled, waits for it to save its state and free its ports, and
     * starts it again with the current settings. MainActivity sees the new
     * port and reloads the page.
     */
    private void restart() {
        final Process old = process;
        stopping = true;
        apiPort = 0;
        new Thread(() -> {
            old.destroy();
            try {
                if (!old.waitFor(10, TimeUnit.SECONDS)) {
                    old.destroyForcibly();
                    old.waitFor();
                }
            } catch (InterruptedException e) {
                old.destroyForcibly();
            }
            new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> {
                if (process != old) {
                    return; // stopped meanwhile
                }
                stopping = false;
                try {
                    start();
                } catch (IOException e) {
                    Log.e(TAG, "cannot restart rustmuled", e);
                    stopSelf();
                }
            });
        }, "rustmuled-restart").start();
    }

    /** Asks the running service, if any, to start rustmuled again. */
    static void restartIfRunning(Context c) {
        if (apiPort != 0) {
            c.startForegroundService(new Intent(c, RustmuleService.class).setAction(ACTION_RESTART));
        }
    }

    @Override
    public void onDestroy() {
        stopping = true;
        apiPort = 0;
        apiToken = "";
        final Process p = process;
        process = null;
        if (p != null) {
            // SIGTERM: rustmuled saves its state and closes connections.
            p.destroy();
            new Thread(() -> {
                try {
                    if (!p.waitFor(10, TimeUnit.SECONDS)) {
                        p.destroyForcibly();
                    }
                } catch (InterruptedException ignored) {
                    p.destroyForcibly();
                }
            }, "rustmuled-stop").start();
        }
        if (wakeLock != null && wakeLock.isHeld()) {
            wakeLock.release();
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    /** Keeps the CPU awake so transfers go on with the screen off. */
    private void acquireWakeLock() {
        // One lock for the service's life, also across restarts.
        if (wakeLock == null) {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "rustmule:transfers");
            wakeLock.setReferenceCounted(false);
        }
        wakeLock.acquire();
    }

    private Notification notification() {
        int immutable = PendingIntent.FLAG_IMMUTABLE;
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, MainActivity.class), immutable);
        PendingIntent stop = PendingIntent.getService(
                this, 1, new Intent(this, RustmuleService.class).setAction(ACTION_STOP), immutable);
        return new Notification.Builder(this, CHANNEL)
                .setContentTitle("rustmule")
                .setContentText("En marcha: descargando y compartiendo")
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentIntent(open)
                .setOngoing(true)
                .addAction(new Notification.Action.Builder(null, "Salir", stop).build())
                .build();
    }

    private static int freePort() throws IOException {
        try (ServerSocket s = new ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1"))) {
            return s.getLocalPort();
        }
    }

    private static String randomToken() {
        byte[] b = new byte[24];
        new SecureRandom().nextBytes(b);
        StringBuilder sb = new StringBuilder();
        for (byte x : b) {
            sb.append(String.format("%02x", x));
        }
        return sb.toString();
    }
}
