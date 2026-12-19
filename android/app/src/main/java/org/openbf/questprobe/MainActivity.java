package org.openbf.questprobe;

import android.os.Bundle;
import android.os.Process;
import android.system.ErrnoException;
import android.system.Os;
import android.util.Log;
import com.google.androidgamesdk.GameActivity;
import java.io.File;

/** Configure the native runtime before GameActivity starts its event loop. */
public final class MainActivity extends GameActivity {
    static {
        System.loadLibrary("game");
    }

    private boolean enabled(String option) {
        return getIntent().getBooleanExtra("org.openbf.quest." + option, false);
    }

    @Override
    protected void onCreate(Bundle state) {
        try {
            Os.setenv("OPENBF_XR_ANDROID_SURFACE", enabled("ANDROID_SURFACE") ? "1" : "0", true);
            Os.setenv("OPENBF_GPU_TIMING", enabled("GPU_TIMING") ? "1" : "0", true);
            File masks = enabled("CAPTURE_VISIBILITY_MASK") ? getExternalFilesDir(null) : null;
            Os.setenv("OPENBF_XR_VISIBILITY_MASK_DIR", masks == null ? "" : masks.getAbsolutePath(), true);
        } catch (ErrnoException error) {
            Log.w("OpenBF", "Could not set OpenXR options", error);
        }
        super.onCreate(state);
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        // winit permits one event loop per process. Only end the dedicated
        // :runtime process on destruction, never on a pause or loss of focus.
        Process.killProcess(Process.myPid());
    }
}
