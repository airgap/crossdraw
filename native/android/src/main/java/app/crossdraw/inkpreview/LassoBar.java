package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PointF;
import android.graphics.RectF;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;
import java.util.ArrayList;

final class LassoBar {
    final HorizontalScrollView bar;
    private final MainActivity activity;
    private final InkEngine engine;
    private final InkView surface;
    private final ArrayList<PointF> points;
    private final Runnable close, changed;
    private final TextView count;
    private final Button remove, copy, cut, move;
    private final Path path = new Path();
    private final Paint outline = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final float unit;
    private AlertDialog coordinates;

    LassoBar(MainActivity activity, InkEngine engine, InkView surface, ArrayList<PointF> points,
             Runnable close, Runnable changed) {
        this.activity = activity;
        bar = new HorizontalScrollView(activity);
        this.engine = engine;
        this.surface = surface;
        this.points = points;
        this.close = close;
        this.changed = changed;
        bar.setContentDescription(activity.getString(R.string.lasso));
        bar.setScrollbarFadingEnabled(false);
        unit = activity.getResources().getDisplayMetrics().density;
        outline.setStyle(Paint.Style.STROKE);
        outline.setStrokeJoin(Paint.Join.ROUND);
        LinearLayout row = new LinearLayout(activity);
        row.setGravity(Gravity.CENTER_VERTICAL);
        bar.addView(row);
        button(row, R.id.lasso_cancel, R.string.cancel, this::cancel);
        count = new TextView(activity);
        count.setId(R.id.lasso_points);
        count.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        row.addView(count);
        if (alphaLock()) {
            TextView lock = new TextView(activity);
            lock.setText(R.string.lasso_locked);
            row.addView(lock);
        }
        button(row, R.id.lasso_add, R.string.lasso_add, () -> coordinates(false));
        remove = button(row, R.id.lasso_remove, R.string.lasso_remove, this::removePoint);
        copy = button(row, R.id.lasso_copy, R.string.lasso_copy, () -> copy(false));
        cut = button(row, R.id.lasso_cut, R.string.lasso_cut, () -> copy(true));
        move = button(row, R.id.lasso_move, R.string.lasso_move, () -> coordinates(true));
        update();
    }

    private Button button(LinearLayout row, int id, int label, Runnable action) {
        Button b = new Button(activity);
        b.setId(id);
        b.setText(label);
        b.setAllCaps(false);
        b.setSingleLine();
        b.setMinHeight(Math.round(48 * unit));
        b.setOnClickListener(v -> {
            if (!surface.hasInput()) action.run();
        });
        row.addView(b);
        return b;
    }

    void dismissDialog() {
        if (coordinates != null) coordinates.dismiss();
    }

    void cancel() {
        dismissDialog();
        surface.cancelInput();
        close.run();
    }

    private void update() {
        int size = points.size();
        count.setText(activity.getString(size < 3 ? R.string.lasso_prompt : R.string.lasso_points, size));
        remove.setEnabled(size > 0);
        copy.setEnabled(size >= 3);
        cut.setEnabled(size >= 3);
        move.setEnabled(size >= 3);
        surface.invalidate();
    }

    void append(float x, float y) {
        if (points.size() == 2048) {
            Toast.makeText(activity, R.string.lasso_limit, Toast.LENGTH_SHORT).show();
            return;
        }
        points.add(new PointF(x, y));
        update();
    }

    void removePoint() {
        if (points.isEmpty()) return;
        points.remove(points.size() - 1);
        update();
    }

    void drawPolygon(Canvas canvas, RectF paper) {
        if (points.isEmpty()) return;
        path.rewind();
        float sx = paper.width() / engine.width(), sy = paper.height() / engine.height();
        for (int i = 0; i < points.size(); i++) {
            PointF point = points.get(i);
            float x = paper.left + point.x * sx, y = paper.top + point.y * sy;
            if (i == 0) path.moveTo(x, y);
            else path.lineTo(x, y);
        }
        if (points.size() >= 3) path.close();
        for (int i = 0; i < points.size(); i++) {
            PointF point = points.get(i);
            path.addCircle(paper.left + point.x * sx, paper.top + point.y * sy, 3 * unit, Path.Direction.CW);
        }
        // The selection must remain visible against both light and dark art.
        outline.setColor(0xffffffff);
        outline.setStrokeWidth(3 * unit);
        canvas.drawPath(path, outline);
        outline.setColor(0xff086cad);
        outline.setStrokeWidth(1.5f * unit);
        canvas.drawPath(path, outline);
    }

    private float[] polygon() {
        float[] xy = new float[points.size() * 2];
        for (int i = 0; i < points.size(); i++) {
            xy[2 * i] = points.get(i).x;
            xy[2 * i + 1] = points.get(i).y;
        }
        return xy;
    }

    private boolean alphaLock() {
        return engine.tool == InkEngine.Tool.SMUDGE ? engine.smudgeAlphaLock : engine.alphaLock;
    }

    private void copy(boolean cut) {
        try {
            long before = engine.revision();
            engine.copyLasso(engine.paintLayer, polygon(), cut, alphaLock());
            close.run();
            if (before != engine.revision()) changed.run();
            Toast.makeText(activity, cut ? R.string.lasso_lifted : R.string.lasso_copied, Toast.LENGTH_LONG).show();
        } catch (IOException e) {
            Toast.makeText(activity, e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void coordinates(boolean moving) {
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        TextView bounds = new TextView(activity);
        bounds.setText(activity.getString(R.string.region_bounds, engine.width(), engine.height()));
        form.addView(bounds);
        EditText[] fields = new EditText[2];
        for (int i = 0; i < 2; i++) {
            EditText field = new EditText(activity);
            TextView label = new TextView(activity);
            if (moving) {
                field.setId(i == 0 ? R.id.region_dx : R.id.region_dy);
                label.setText(i == 0 ? R.string.region_dx : R.string.region_dy);
            } else {
                field.setId(i == 0 ? R.id.region_x : R.id.region_y);
                label.setText(i == 0 ? R.string.region_x : R.string.region_y);
            }
            label.setLabelFor(field.getId());
            field.setInputType(InputType.TYPE_CLASS_NUMBER | (moving ? InputType.TYPE_NUMBER_FLAG_SIGNED : 0));
            field.setText(String.valueOf(0));
            field.setSelectAllOnFocus(true);
            fields[i] = field;
            form.addView(label);
            form.addView(field);
        }
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(form);
        AlertDialog dialog = new AlertDialog.Builder(activity)
            .setTitle(moving ? R.string.move_region : R.string.lasso_add)
            .setView(scroll).setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, null).show();
        coordinates = dialog;
        dialog.setOnDismissListener(ignored -> coordinates = null);
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> {
            if (surface.lasso != this || !bar.isAttachedToWindow()) return;
            int[] values = new int[2];
            for (int i = 0; i < 2; i++) {
                try {
                    values[i] = Integer.parseInt(fields[i].getText().toString());
                } catch (NumberFormatException e) {
                    fields[i].setError(activity.getString(R.string.integer_required));
                    fields[i].requestFocus();
                    return;
                }
                if (!moving && (values[i] < 0 || values[i] > (i == 0 ? engine.width() : engine.height()))) {
                    fields[i].setError(bounds.getText());
                    fields[i].requestFocus();
                    return;
                }
            }
            if (!moving) {
                append(values[0], values[1]);
                dialog.dismiss();
                return;
            }
            try {
                long before = engine.revision();
                engine.moveLasso(engine.paintLayer, polygon(), values[0], values[1], alphaLock());
                dialog.dismiss();
                close.run();
                if (before != engine.revision()) changed.run();
            } catch (IOException e) {
                Toast.makeText(activity, e.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
    }
}
