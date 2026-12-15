package app.crossdraw.inkpreview;

import android.app.Activity;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

// Desktop windows (Samsung DeX) draw a caption above the content; a transparent caption
// background with light buttons over a black strip keeps it from clashing with the dark UI.
final class CaptionBar extends Drawable {
    private final Paint paint = new Paint();
    private int height;

    private CaptionBar() {
        paint.setColor(0xff000000);
    }

    static void apply(Activity activity) {
        if (Build.VERSION.SDK_INT < 35) return;
        View content = activity.findViewById(android.R.id.content);
        CaptionBar strip = new CaptionBar();
        // The strip only covers the caption inset, which the fitsSystemWindows root leaves as padding.
        content.setForeground(strip);
        content.setOnApplyWindowInsetsListener((view, insets) -> {
            int top = insets.getInsets(WindowInsets.Type.captionBar()).top;
            if (top != strip.height) {
                strip.height = top;
                strip.invalidateSelf();
            }
            return view.onApplyWindowInsets(insets);
        });
        // Clearing the light bit too gives light caption buttons on the black strip.
        activity.getWindow().getInsetsController().setSystemBarsAppearance(
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND,
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND
                | WindowInsetsController.APPEARANCE_LIGHT_CAPTION_BARS);
    }

    @Override public void draw(Canvas canvas) {
        canvas.drawRect(getBounds().left, getBounds().top, getBounds().right, getBounds().top + height, paint);
    }

    @Override public void setAlpha(int alpha) {
        paint.setAlpha(alpha);
    }

    @Override public void setColorFilter(ColorFilter filter) {
        paint.setColorFilter(filter);
    }

    @Override public int getOpacity() {
        return PixelFormat.TRANSLUCENT;
    }
}
