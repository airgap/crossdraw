package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.graphics.Bitmap;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;
import java.nio.ByteBuffer;

final class FrameDialog {
    static void show(MainActivity activity, InkEngine engine, Runnable changed) {
        int count = engine.frameCount();
        int margin = Math.round(20 * activity.getResources().getDisplayMetrics().density);
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(margin, margin / 2, margin, 0);
        TextView help = new TextView(activity);
        help.setText(R.string.frame_help);
        form.addView(help);
        if (count > 0) {
            TextView position = new TextView(activity);
            form.addView(position);
            ImageView preview = new ImageView(activity);
            preview.setId(R.id.frame_preview);
            preview.setAdjustViewBounds(true);
            preview.setMaxHeight(10 * margin);
            form.addView(preview);
            SeekBar scrub = new SeekBar(activity);
            scrub.setId(R.id.scrub);
            scrub.setContentDescription(activity.getString(R.string.preview_frame));
            scrub.setMax(count - 1);
            scrub.setEnabled(count > 1);
            scrub.setProgress(count - 1);
            form.addView(scrub);
            Bitmap bitmap = Bitmap.createBitmap(engine.width(), engine.height(), Bitmap.Config.ARGB_8888);
            ByteBuffer pixels = ByteBuffer.allocateDirect(bitmap.getByteCount());
            SeekBar.OnSeekBarChangeListener listener = new SeekBar.OnSeekBarChangeListener() {
                private boolean dragging;

                @Override public void onProgressChanged(SeekBar bar, int frame, boolean user) {
                    position.setText(activity.getString(R.string.frame_position, frame + 1, count));
                    if (dragging) return;
                    try {
                        pixels.rewind();
                        engine.framePixels(frame, pixels);
                        bitmap.copyPixelsFromBuffer(pixels);
                        preview.setImageBitmap(bitmap);
                        preview.setContentDescription(position.getText());
                    } catch (IOException error) {
                        preview.setImageDrawable(null);
                        position.setText(error.getMessage());
                    }
                }
                @Override public void onStartTrackingTouch(SeekBar bar) {
                    // Rendering composites the full page. Avoid doing so on every drag sample.
                    dragging = true;
                    preview.setVisibility(View.INVISIBLE);
                }
                @Override public void onStopTrackingTouch(SeekBar bar) {
                    dragging = false;
                    onProgressChanged(bar, bar.getProgress(), true);
                    preview.setVisibility(View.VISIBLE);
                }
            };
            scrub.setOnSeekBarChangeListener(listener);
            listener.onProgressChanged(scrub, count - 1, false);
        }
        TextView label = new TextView(activity);
        label.setText(R.string.duration);
        label.setLabelFor(R.id.duration);
        form.addView(label);
        EditText duration = new EditText(activity);
        duration.setId(R.id.duration);
        duration.setInputType(InputType.TYPE_CLASS_NUMBER);
        duration.setFilters(new InputFilter[]{new InputFilter.LengthFilter(6)});
        duration.setText(String.valueOf(100));
        duration.setSelectAllOnFocus(true);
        form.addView(duration);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(form);
        AlertDialog.Builder builder = new AlertDialog.Builder(activity)
            .setTitle(activity.getString(R.string.frame_count, count))
            .setView(scroll)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.capture, null);
        if (count > 0) {
            builder.setNeutralButton(R.string.clear_frames, (dialog, which) -> {
                try {
                    engine.clearFrames();
                    changed.run();
                } catch (IOException error) {
                    Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                }
            });
        }
        AlertDialog dialog = builder.show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String value = duration.getText().toString();
            if (!value.matches("[0-9]{1,6}") || Integer.parseInt(value) < 20 || Integer.parseInt(value) > 600000) {
                duration.setError(activity.getString(R.string.invalid_duration));
                return;
            }
            try {
                int index = engine.captureFrame(Integer.parseInt(value));
                changed.run();
                dialog.dismiss();
                Toast.makeText(activity, activity.getString(R.string.captured, index + 1), Toast.LENGTH_SHORT).show();
            } catch (IOException error) {
                Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
    }
}
