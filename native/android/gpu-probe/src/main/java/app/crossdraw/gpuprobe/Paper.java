package app.crossdraw.gpuprobe;

import android.app.Activity;
import android.graphics.PixelFormat;
import android.os.Bundle;
import android.view.Gravity;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.widget.FrameLayout;

public final class Paper extends Activity implements SurfaceHolder.Callback {
    SurfaceView view;
    int w, h, created, destroyed;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        FrameLayout mount = new FrameLayout(this);
        setContentView(mount);
        view = new SurfaceView(this);
        view.getHolder().setFormat(PixelFormat.RGBA_8888);
        view.getHolder().addCallback(this);
        mount.addView(view, new FrameLayout.LayoutParams(1024, 768, Gravity.CENTER));
    }

    @Override public void surfaceCreated(SurfaceHolder holder) {
        created++;
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        w = width;
        h = height;
    }

    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        w = h = 0;
        destroyed++;
    }
}
