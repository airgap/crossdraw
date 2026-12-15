package app.crossdraw.inkpreview;

import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.RectF;
import java.io.IOException;

final class PointDrag {
    private final String layerId, cel;
    private final int layer, width, height;
    private final long revision;
    private final float[] samples, handles;
    private final Paint pen = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Path path = new Path();
    private int selected = -1;
    private float downX, downY, x, y, slop;

    PointDrag(InkEngine engine, int index) throws IOException {
        layer = index;
        layerId = engine.layerId(index);
        cel = engine.activeCel();
        revision = engine.revision();
        width = engine.width();
        height = engine.height();
        samples = engine.layerPoints(index);
        handles = new float[samples.length / 3 * 2];
        pen.setStrokeCap(Paint.Cap.ROUND);
        pen.setStrokeJoin(Paint.Join.ROUND);
    }

    boolean targets(InkEngine engine, int index, String id) {
        return layerId.equals(id) && cel.equals(engine.activeCel())
            && engine.layerVisible(index);
    }

    void cancel() { selected = -1; }

    // A paper-space radius makes the same handle difficult to acquire at low zoom.
    private int nearest(InkView view, RectF paper, float px, float py, float radius) {
        int hit = -1;
        float best = radius * radius;
        for (int i = 0; i < samples.length; i += 3) {
            float sx = paper.left + samples[i] * paper.width() / width;
            float sy = paper.top + samples[i + 1] * paper.height() / height;
            if (sx < 0 || sy < 0 || sx > view.getWidth() || sy > view.getHeight()) continue;
            float dx = sx - px, dy = sy - py;
            float distance = dx * dx + dy * dy;
            if (distance < best) {
                best = distance;
                hit = i;
            }
        }
        return hit;
    }

    void begin(InkView view, RectF paper, float px, float py, float radius, float threshold) {
        selected = nearest(view, paper, px, py, radius);
        if (selected < 0) return;
        downX = px;
        downY = py;
        slop = threshold;
        x = samples[selected];
        y = samples[selected + 1];
    }

    void move(RectF paper, float px, float py) {
        if (selected < 0) return;
        float dx = px - downX, dy = py - downY;
        // Preserve the initial offset so a tap near the handle cannot move the point.
        if (dx * dx + dy * dy < slop * slop) {
            x = samples[selected];
            y = samples[selected + 1];
            return;
        }
        x = Math.max(0, Math.min(width, samples[selected] + dx * width / paper.width()));
        y = Math.max(0, Math.min(height, samples[selected + 1] + dy * height / paper.height()));
    }

    boolean commit(InkEngine engine) throws IOException {
        int i = selected;
        selected = -1;
        if (i < 0 || (samples[i] == x && samples[i + 1] == y)) return false;
        if (engine.revision() != revision || !cel.equals(engine.activeCel()) || engine.layerIndex(layerId) != layer) {
            return false;
        }
        engine.movePointXY(layer, i / 3, x, y);
        return engine.revision() != revision;
    }

    void draw(InkView view, Canvas canvas, RectF paper, float unit, boolean hovering, float px, float py) {
        int hot = hovering ? nearest(view, paper, px, py, 12 * unit) : selected;
        path.rewind();
        int used = 0;
        float hotX = 0, hotY = 0;
        for (int i = 0; i < samples.length; i += 3) {
            float sx = paper.left + (i == selected ? x : samples[i]) * paper.width() / width;
            float sy = paper.top + (i == selected ? y : samples[i + 1]) * paper.height() / height;
            if (i == hot) {
                hotX = sx;
                hotY = sy;
            }
            // Dense paths stay legible while every sample remains available for hit testing.
            if (used == 0 || Math.abs(sx - handles[used - 2]) > 12 * unit
                    || Math.abs(sy - handles[used - 1]) > 12 * unit) {
                handles[used++] = sx;
                handles[used++] = sy;
            }
            if (i == 0) path.moveTo(sx, sy);
            else path.lineTo(sx, sy);
        }
        pen.setStyle(Paint.Style.STROKE);
        pen.setColor(0xffffffff);
        pen.setStrokeWidth(3 * unit);
        canvas.drawPath(path, pen);
        pen.setStrokeWidth(9 * unit);
        canvas.drawPoints(handles, 0, used, pen);
        pen.setColor(0xff00668f);
        pen.setStrokeWidth(1.5f * unit);
        canvas.drawPath(path, pen);
        pen.setStrokeWidth(6 * unit);
        canvas.drawPoints(handles, 0, used, pen);
        if (hot >= 0) {
            pen.setStyle(Paint.Style.FILL);
            pen.setColor(0xff202833);
            canvas.drawCircle(hotX, hotY, 9 * unit, pen);
            pen.setColor(0xffffad50);
            canvas.drawCircle(hotX, hotY, 7 * unit, pen);
        }
    }
}
