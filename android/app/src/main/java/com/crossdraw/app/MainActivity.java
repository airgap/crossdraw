package com.crossdraw.app;

import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;

import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    @Override
    public void onCreate(Bundle state) {
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) paintCaptionBlack();
    }

    private void paintCaptionBlack() {
        View content = findViewById(android.R.id.content);
        LayerDrawable strip = new LayerDrawable(new ColorDrawable[] { new ColorDrawable(Color.BLACK) });
        strip.setLayerGravity(0, Gravity.TOP | Gravity.FILL_HORIZONTAL);
        strip.setLayerHeight(0, 0);
        content.setOnApplyWindowInsetsListener((v, insets) -> {
            int caption = insets.getInsets(WindowInsets.Type.captionBar()).top;
            if (strip.getLayerHeight(0) != caption) strip.setLayerHeight(0, caption);
            // setPadding and setBackground already skip relayout when nothing changed.
            v.setPadding(v.getPaddingLeft(), caption, v.getPaddingRight(), v.getPaddingBottom());
            v.setBackground(caption > 0 ? strip : null);
            // Children must not reserve the caption again (SystemBars turns these into the safe-area CSS).
            return insets.inset(0, caption, 0, 0);
        });
        // LIGHT_CAPTION_BARS is masked but not set, so the caption buttons draw light over the black layer.
        getWindow().getInsetsController().setSystemBarsAppearance(
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND,
            WindowInsetsController.APPEARANCE_TRANSPARENT_CAPTION_BAR_BACKGROUND
                | WindowInsetsController.APPEARANCE_LIGHT_CAPTION_BARS);
    }
}
