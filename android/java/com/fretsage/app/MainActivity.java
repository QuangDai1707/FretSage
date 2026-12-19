package com.fretsage.app;

import android.Manifest;
import android.app.NativeActivity;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.View;

/** Asks for the microphone and hides the system bars. Everything else is in Rust. */
public class MainActivity extends NativeActivity {
    static {
        System.loadLibrary("fretsage_app");
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, 1);
        }
    }

    /** Implemented in Rust: closes the microphone and silences the speakers. */
    private static native void setPaused(boolean paused);

    @Override
    protected void onPause() {
        setPaused(true);
        super.onPause();
    }

    @Override
    protected void onResume() {
        setPaused(false);
        super.onResume();
    }

    @Override
    @SuppressWarnings("deprecation") // The replacement needs Android 11; we support 8.
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }
}
