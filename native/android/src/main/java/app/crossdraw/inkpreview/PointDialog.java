package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.text.InputType;
import android.view.MotionEvent;
import android.view.View;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;
import java.math.BigDecimal;

final class PointDialog {
    static void show(MainActivity activity, InkEngine engine, int layer, Runnable changed) throws IOException {
        float[] path = engine.layerPoints(layer);
        long revision = engine.revision();
        String cel = engine.activeCel();
        String id = engine.layerId(layer);
        int count = path.length / 3;
        int margin = Math.round(20 * activity.getResources().getDisplayMetrics().density);
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(margin, margin / 2, margin, 0);
        TextView help = new TextView(activity);
        help.setText(R.string.point_select);
        form.addView(help);
        SeekBar selector = new SeekBar(activity);
        selector.setId(R.id.point_index);
        selector.setMax(count - 1);
        selector.setKeyProgressIncrement(1);
        selector.setEnabled(count > 1);
        View plot = new View(activity) {
            final Paint pen = new Paint(Paint.ANTI_ALIAS_FLAG);
            final Path line = new Path();
            float scale, left, top;

            @Override protected void onSizeChanged(int w, int h, int oldWidth, int oldHeight) {
                float minX = path[0], maxX = minX, minY = path[1], maxY = minY;
                for (int i = 3; i < path.length; i += 3) {
                    minX = Math.min(minX, path[i]);
                    maxX = Math.max(maxX, path[i]);
                    minY = Math.min(minY, path[i + 1]);
                    maxY = Math.max(maxY, path[i + 1]);
                }
                scale = Math.min((w - margin) / Math.max(1, maxX - minX), (h - margin) / Math.max(1, maxY - minY));
                left = (w - scale * (minX + maxX)) / 2;
                top = (h - scale * (minY + maxY)) / 2;
                line.rewind();
                line.moveTo(left + path[0] * scale, top + path[1] * scale);
                for (int i = 3; i < path.length; i += 3) line.lineTo(left + path[i] * scale, top + path[i + 1] * scale);
            }

            @Override protected void onDraw(Canvas canvas) {
                pen.setStyle(Paint.Style.STROKE);
                pen.setStrokeWidth(margin / 10f);
                pen.setColor(0xffd5e7ff);
                canvas.drawPath(line, pen);
                int i = selector.getProgress() * 3;
                pen.setStyle(Paint.Style.FILL);
                pen.setColor(0xffffad50);
                canvas.drawCircle(left + path[i] * scale, top + path[i + 1] * scale,
                    margin * (.2f + path[i + 2] * .25f), pen);
            }

            @Override public boolean onTouchEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_UP
                        && (android.os.Build.VERSION.SDK_INT < 33 || (event.getFlags() & MotionEvent.FLAG_CANCELED) == 0)) {
                    float best = Float.POSITIVE_INFINITY;
                    int nearest = 0;
                    for (int i = 0; i < path.length; i += 3) {
                        float dx = left + path[i] * scale - event.getX();
                        float dy = top + path[i + 1] * scale - event.getY();
                        float distance = dx * dx + dy * dy;
                        if (distance < best) {
                            best = distance;
                            nearest = i / 3;
                        }
                    }
                    selector.setProgress(nearest);
                    performClick();
                }
                return true;
            }

            @Override public boolean performClick() {
                super.performClick();
                return true;
            }
        };
        plot.setId(R.id.point_plot);
        plot.setBackgroundResource(R.drawable.layer_control);
        plot.setClickable(true);
        plot.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        form.addView(plot, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 6 * margin));
        TextView label = new TextView(activity);
        label.setLabelFor(R.id.point_index);
        form.addView(label);
        form.addView(selector);
        int[] ids = {R.id.point_x, R.id.point_y, R.id.point_pressure};
        int[] labels = {R.string.point_x, R.string.point_y, R.string.point_pressure};
        int[] limits = {engine.width(), engine.height(), 1};
        EditText[] fields = new EditText[3];
        for (int i = 0; i < fields.length; i++) {
            LinearLayout row = new LinearLayout(activity);
            TextView name = new TextView(activity);
            name.setText(labels[i]);
            name.setLabelFor(ids[i]);
            row.addView(name, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
            EditText field = new EditText(activity);
            field.setId(ids[i]);
            field.setSingleLine(true);
            field.setRawInputType(InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL);
            field.setSelectAllOnFocus(true);
            row.addView(field, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1));
            fields[i] = field;
            form.addView(row);
        }
        CheckBox insert = new CheckBox(activity);
        insert.setText(R.string.point_insert);
        insert.setId(R.id.point_insert);
        form.addView(insert);
        Button delete = new Button(activity);
        delete.setId(R.id.point_delete);
        delete.setText(R.string.point_delete);
        delete.setAllCaps(false);
        delete.setEnabled(count > 1);
        form.addView(delete);
        String[] initial = new String[3];
        Runnable populate = () -> {
            int n = selector.getProgress();
            label.setText(activity.getString(R.string.point_number, n + 1, count));
            for (int i = 0; i < fields.length; i++) {
                float value = path[n * 3 + i];
                if (insert.isChecked() && n + 1 < count) value = (value + path[n * 3 + 3 + i]) / 2;
                fields[i].setError(null);
                initial[i] = new BigDecimal(Float.toString(value)).toPlainString();
                fields[i].setText(initial[i]);
            }
            plot.invalidate();
        };
        selector.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar bar, int n, boolean user) { populate.run(); }
            @Override public void onStartTrackingTouch(SeekBar bar) {}
            @Override public void onStopTrackingTouch(SeekBar bar) {}
        });
        insert.setOnCheckedChangeListener((button, checked) -> {
            delete.setEnabled(count > 1 && !checked);
            for (int i = 0; i < fields.length; i++) {
                if (!initial[i].contentEquals(fields[i].getText())) return;
            }
            populate.run();
        });
        populate.run();
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(form);
        AlertDialog dialog = new AlertDialog.Builder(activity).setTitle(R.string.edit_points)
            .setView(scroll).setNegativeButton(R.string.cancel, null).setPositiveButton(R.string.apply, null).show();
        View.OnClickListener commit = button -> {
            if (engine.revision() != revision || !engine.activeCel().equals(cel)
                    || engine.layerIndex(id) != layer) {
                dialog.dismiss();
                Toast.makeText(activity, R.string.changed, Toast.LENGTH_LONG).show();
                return;
            }
            int n = selector.getProgress();
            try {
                if (button == delete) {
                    engine.deletePoint(layer, n);
                } else {
                    float[] sample = new float[3];
                    for (int i = 0; i < fields.length; i++) {
                        String value = fields[i].getText().toString().replace(',', '.');
                        if (!value.matches("[0-9]+([.][0-9]*)?|[.][0-9]+")
                                || new BigDecimal(value).compareTo(BigDecimal.valueOf(limits[i])) > 0) {
                            fields[i].setError(activity.getString(R.string.point_range, limits[i]));
                            fields[i].requestFocus();
                            return;
                        }
                        sample[i] = Float.parseFloat(value);
                    }
                    int previous = insert.isChecked() ? n : n - 1;
                    if (previous >= 0 && matches(path, previous, sample) || n + 1 < count && matches(path, n + 1, sample)) {
                        fields[0].setError(activity.getString(R.string.point_coincident));
                        fields[0].requestFocus();
                        return;
                    }
                    if (insert.isChecked()) engine.insertPoint(layer, n + 1, sample[0], sample[1], sample[2]);
                    else if (path[n * 3 + 2] != sample[2]) engine.movePoint(layer, n, sample[0], sample[1], sample[2]);
                    else if (!matches(path, n, sample)) engine.movePointXY(layer, n, sample[0], sample[1]);
                }
                if (engine.revision() != revision) changed.run();
                dialog.dismiss();
            } catch (IOException error) {
                Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        };
        delete.setOnClickListener(commit);
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(commit);
    }

    private static boolean matches(float[] path, int n, float[] sample) {
        return path[n * 3] == sample[0] && path[n * 3 + 1] == sample[1];
    }
}
