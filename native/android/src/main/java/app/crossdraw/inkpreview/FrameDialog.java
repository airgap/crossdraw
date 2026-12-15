package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.graphics.Bitmap;
import android.os.SystemClock;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.widget.Button;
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
    private static Button action(LinearLayout row, int id, int label) {
        Button button = new Button(row.getContext());
        button.setText(label);
        button.setId(id);
        button.setAllCaps(false);
        row.addView(button, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
        return button;
    }

    static AlertDialog show(MainActivity activity, InkEngine engine, Runnable changed) {
        int count = engine.frameCount();
        int current = engine.currentFrame();
        boolean raster = engine.hasRaster();
        int margin = Math.round(20 * activity.getResources().getDisplayMetrics().density);
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(margin, margin / 2, margin, 0);
        TextView help = new TextView(activity);
        help.setText(raster ? R.string.frame_raster_help : R.string.frame_help);
        form.addView(help);
        SeekBar scrub = new SeekBar(activity);
        TextView label = new TextView(activity);
        label.setText(R.string.duration);
        label.setLabelFor(R.id.duration);
        EditText duration = new EditText(activity);
        duration.setId(R.id.duration);
        duration.setInputType(InputType.TYPE_CLASS_NUMBER);
        duration.setFilters(new InputFilter[]{new InputFilter.LengthFilter(6)});
        duration.setText(String.valueOf(100));
        duration.setSelectAllOnFocus(true);
        EditText selected = new EditText(activity);
        LinearLayout actions = new LinearLayout(activity);
        Button edit = action(actions, R.id.edit_frame, R.string.edit_frame);
        Button copy = action(actions, R.id.copy_frame, R.string.copy_frame);
        LinearLayout order = new LinearLayout(activity);
        Button earlier = action(order, R.id.frame_earlier, R.string.frame_earlier);
        Button later = action(order, R.id.frame_later, R.string.frame_later);
        LinearLayout timing = new LinearLayout(activity);
        Button set = action(timing, R.id.set_duration, R.string.set_duration);
        Button refresh = action(timing, R.id.recapture_frame, R.string.recapture_frame);
        LinearLayout removal = new LinearLayout(activity);
        Button remove = action(removal, R.id.delete_frame, R.string.delete_frame);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(form);
        AlertDialog.Builder builder = new AlertDialog.Builder(activity)
            .setTitle(count == 0 ? activity.getString(R.string.frames)
                : activity.getString(R.string.active_frame, current + 1, count))
            .setView(scroll)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.capture, null);
        if (count > 0) {
            builder.setNeutralButton(R.string.clear_frames, (dialog, which) ->
                new AlertDialog.Builder(activity)
                    .setMessage(activity.getString(R.string.clear_frames_prompt, current + 1))
                    .setNegativeButton(R.string.cancel, null)
                    .setPositiveButton(R.string.clear_frames, (confirm, button) -> {
                        try {
                            engine.clearFrames();
                            changed.run();
                        } catch (IOException error) {
                            Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                        }
                    }).show());
        }
        AlertDialog dialog = builder.create();
        if (count > 0) {
            TextView position = new TextView(activity);
            form.addView(position);
            ImageView preview = new ImageView(activity);
            preview.setId(R.id.frame_preview);
            preview.setAdjustViewBounds(true);
            preview.setMaxHeight(10 * margin);
            form.addView(preview);
            scrub.setId(R.id.scrub);
            scrub.setContentDescription(activity.getString(R.string.preview_frame));
            scrub.setMax(count - 1);
            scrub.setEnabled(count > 1);
            scrub.setProgress(current);
            LinearLayout transport = new LinearLayout(activity);
            transport.setGravity(android.view.Gravity.CENTER_VERTICAL);
            Button play = action(transport, R.id.play_frames, R.string.play_frames);
            transport.addView(scrub, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 2));
            form.addView(transport);
            form.addView(actions);
            form.addView(order);
            form.addView(removal);
            TextView selectedLabel = new TextView(activity);
            selectedLabel.setText(R.string.frame_duration);
            selectedLabel.setLabelFor(R.id.preview_duration);
            form.addView(selectedLabel);
            selected.setId(R.id.preview_duration);
            selected.setInputType(InputType.TYPE_CLASS_NUMBER);
            selected.setFilters(new InputFilter[]{new InputFilter.LengthFilter(6)});
            selected.setSelectAllOnFocus(true);
            form.addView(selected);
            Bitmap bitmap = Bitmap.createBitmap(engine.width(), engine.height(), Bitmap.Config.ARGB_8888);
            ByteBuffer pixels = ByteBuffer.allocateDirect(bitmap.getByteCount());
            class Preview implements SeekBar.OnSeekBarChangeListener, Runnable {
                private boolean dragging;
                private final double[] ends = new double[count];
                private long start;
                private double offset;
                private boolean playing;
                private boolean looping;

                private void playback(boolean active) {
                    playing = active;
                    play.setText(active ? R.string.pause_frames : R.string.play_frames);
                    dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(!active);
                    dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setEnabled(!active);
                    selected.setEnabled(!active);
                    controls(scrub.getProgress(), true);
                    if (!active) scrub.removeCallbacks(this);
                }

                void toggle() {
                    if (playing) {
                        playback(false);
                        return;
                    }
                    try {
                        looping = engine.frameLooping();
                        double total = 0;
                        for (int i = 0; i < count; i++) {
                            total += engine.frameDuration(i);
                            ends[i] = total;
                        }
                    } catch (IOException error) {
                        position.setText(error.getMessage());
                        return;
                    }
                    int frame = scrub.getProgress();
                    if (!looping && frame == count - 1) frame = 0;
                    offset = frame == 0 ? 0 : ends[frame - 1];
                    start = SystemClock.uptimeMillis();
                    playback(true);
                    run();
                }

                @Override public void run() {
                    if (!playing || !scrub.isAttachedToWindow()) return;
                    // The timeline clock includes compositing time and retains fractional frame lengths.
                    long now = SystemClock.uptimeMillis();
                    double elapsed = now - start + offset;
                    if (!looping && elapsed >= ends[count - 1]) {
                        scrub.setProgress(count - 1);
                        playback(false);
                        return;
                    }
                    elapsed %= ends[count - 1];
                    int frame = 0;
                    while (frame + 1 < count && elapsed >= ends[frame]) frame++;
                    scrub.setProgress(frame);
                    if (playing) {
                        long delay = (long) Math.ceil(ends[frame] - elapsed);
                        scrub.postDelayed(this, Math.max(1, delay - (SystemClock.uptimeMillis() - now)));
                    }
                }

                private void controls(int frame, boolean ready) {
                    play.setEnabled(count > 1 && (playing || ready));
                    ready &= !playing;
                    edit.setEnabled(ready && frame != current);
                    copy.setEnabled(ready && !raster);
                    set.setEnabled(ready);
                    refresh.setEnabled(ready);
                    earlier.setEnabled(ready && frame > 0);
                    later.setEnabled(ready && frame + 1 < count);
                    remove.setEnabled(ready && count > 1);
                }

                @Override public void onProgressChanged(SeekBar bar, int frame, boolean user) {
                    if (user && playing) playback(false);
                    controls(frame, false);
                    try {
                        position.setText(activity.getString(R.string.frame_position,
                            frame + 1, count, engine.frameSource(frame) + 1));
                        if (dragging) return;
                        pixels.rewind();
                        engine.framePixels(frame, pixels);
                        bitmap.copyPixelsFromBuffer(pixels);
                        preview.setImageBitmap(bitmap);
                        preview.setContentDescription(position.getText());
                        selected.setText(String.valueOf(Math.round(engine.frameDuration(frame))));
                        selected.setError(null);
                        controls(frame, true);
                    } catch (IOException error) {
                        if (playing) playback(false);
                        controls(frame, false);
                        preview.setImageDrawable(null);
                        position.setText(error.getMessage());
                    }
                }
                @Override public void onStartTrackingTouch(SeekBar bar) {
                    // Rendering composites the full page. Avoid doing so on every drag sample.
                    if (playing) playback(false);
                    dragging = true;
                    controls(bar.getProgress(), false);
                    preview.setVisibility(View.INVISIBLE);
                }
                @Override public void onStopTrackingTouch(SeekBar bar) {
                    dragging = false;
                    onProgressChanged(bar, bar.getProgress(), true);
                    preview.setVisibility(View.VISIBLE);
                }
            }
            Preview listener = new Preview();
            play.setOnClickListener(view -> listener.toggle());
            scrub.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
                @Override public void onViewAttachedToWindow(View view) {}
                @Override public void onViewDetachedFromWindow(View view) {
                    if (listener.playing) listener.playback(false);
                }
            });
            scrub.setOnSeekBarChangeListener(listener);
            listener.onProgressChanged(scrub, current, false);
        }
        if (count > 0) {
            form.addView(timing);
            TextView explanation = new TextView(activity);
            explanation.setText(R.string.frame_overrides);
            form.addView(explanation);
        }
        form.addView(label);
        form.addView(duration);
        dialog.show();
        View.OnClickListener modify = view -> {
            int index = scrub.getProgress();
            long before = engine.revision();
            try {
                if (view == copy) engine.copyFrame(index);
                else if (view == edit) engine.selectFrame(index);
                else if (view == refresh) engine.recaptureFrame(index);
                else if (view == earlier) engine.moveFrame(index, index - 1);
                else if (view == later) engine.moveFrame(index, index + 1);
                if (engine.revision() != before) changed.run();
                dialog.dismiss();
            } catch (IOException error) {
                Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        };
        edit.setOnClickListener(modify);
        copy.setOnClickListener(modify);
        refresh.setOnClickListener(modify);
        earlier.setOnClickListener(modify);
        later.setOnClickListener(modify);
        remove.setOnClickListener(view -> {
            int index = scrub.getProgress();
            dialog.dismiss();
            new AlertDialog.Builder(activity)
                .setMessage(activity.getString(R.string.delete_frame_prompt, index + 1))
                .setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.delete_frame, (confirm, which) -> {
                    try {
                        engine.deleteFrame(index);
                        changed.run();
                    } catch (IOException error) {
                        Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                    }
                }).show();
        });
        View.OnClickListener timed = view -> {
            EditText field = view == set ? selected : duration;
            String value = field.getText().toString();
            try {
                // A browser frame may inherit a fractional duration from its timeline fps.
                if (view == set && value.equals(String.valueOf(Math.round(engine.frameDuration(scrub.getProgress()))))) {
                    dialog.dismiss();
                    return;
                }
                if (!value.matches("[0-9]{1,6}") || Integer.parseInt(value) < 20 || Integer.parseInt(value) > 600000) {
                    field.setError(activity.getString(R.string.invalid_duration));
                    return;
                }
                int ms = Integer.parseInt(value);
                if (view == set) {
                    long before = engine.revision();
                    engine.setFrameDuration(scrub.getProgress(), ms);
                    if (engine.revision() != before) changed.run();
                } else {
                    int index = engine.captureFrame(ms);
                    changed.run();
                    Toast.makeText(activity, activity.getString(R.string.captured, index + 1), Toast.LENGTH_SHORT).show();
                }
                dialog.dismiss();
            } catch (IOException error) {
                Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        };
        set.setOnClickListener(timed);
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(timed);
        return dialog;
    }
}
