package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.text.InputType;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.ScrollView;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ArrayAdapter;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.CheckedTextView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.SeekBar;
import android.widget.Spinner;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;

final class LayerPanel {
    private final MainActivity activity;
    private final InkEngine engine;
    private final InkView surface;
    private final Runnable changed;
    private final Button toggle, up, down, visibility, delete, style, effects, addPaint, more;
    private final TextView heading;
    private final ListView list;
    private final LinearLayout panel;
    private String selected;
    private String activeCel;
    private int index = -1;

    LayerPanel(MainActivity activity, InkEngine engine, InkView surface, Runnable changed,
               Button toggle, LinearLayout workspace, boolean stacked, boolean scrollLayers) {
        this.activity = activity;
        this.engine = engine;
        this.surface = surface;
        this.changed = changed;
        this.toggle = toggle;
        float density = activity.getResources().getDisplayMetrics().density;
        int unit = Math.round(density);
        panel = new LinearLayout(activity);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setVisibility(View.GONE);
        panel.setBackgroundColor(0xff19202b);
        panel.setPadding(4 * unit, 0, 4 * unit, 4 * unit);
        int width = Math.round(236 * density);
        workspace.addView(panel, stacked
            ? new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1)
            : new LinearLayout.LayoutParams(width, ViewGroup.LayoutParams.MATCH_PARENT));

        heading = new TextView(activity);
        heading.setTextSize(16);
        heading.setTextColor(Color.WHITE);
        heading.setPadding(10 * unit, 6 * unit, 10 * unit, 6 * unit);
        panel.addView(heading);
        list = new ListView(activity);
        list.setId(R.id.layer_list);
        list.setDrawSelectorOnTop(true);
        list.setContentDescription(activity.getString(R.string.layer_list));
        list.setChoiceMode(ListView.CHOICE_MODE_SINGLE);
        list.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return engine.layerCount(); }
            @Override public String getItem(int position) {
                int layer = getCount() - 1 - position;
                String name = engine.layerName(layer);
                if (engine.isRaster(layer)) name = activity.getString(R.string.paint_name, name);
                return engine.layerVisible(layer) ? name : activity.getString(R.string.layer_hidden, name);
            }
            @Override public long getItemId(int position) { return position; }
            @Override public View getView(int position, View recycled, ViewGroup parent) {
                CheckedTextView row = (CheckedTextView) recycled;
                if (row == null) {
                    row = (CheckedTextView) activity.getLayoutInflater().inflate(
                        android.R.layout.simple_list_item_single_choice, parent, false);
                    row.setBackgroundResource(R.drawable.layer_control);
                    row.setSingleLine();
                    row.setEllipsize(TextUtils.TruncateAt.END);
                    row.setTextColor(Color.WHITE);
                    GradientDrawable swatch = new GradientDrawable();
                    swatch.setShape(GradientDrawable.OVAL);
                    swatch.setSize(Math.round(16 * density), Math.round(16 * density));
                    swatch.setStroke(unit, 0xffc2ccd9);
                    row.setCompoundDrawablesRelativeWithIntrinsicBounds(swatch, null, null, null);
                    row.setCompoundDrawablePadding(Math.round(8 * density));
                }
                GradientDrawable swatch = (GradientDrawable) row.getCompoundDrawablesRelative()[0];
                swatch.setColor(0xff000000 | engine.layerRgb(getCount() - 1 - position));
                row.setText(getItem(position));
                return row;
            }
        });
        list.setOnItemClickListener((parent, row, position, id) -> {
            if (surface.hasInput()) {
                list.setItemChecked(engine.layerCount() - 1 - index, true);
                return;
            }
            select(engine.layerCount() - 1 - position, true);
        });
        panel.addView(list, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        LinearLayout tools = new LinearLayout(activity);
        LinearLayout order = tools;
        LinearLayout actions = tools;
        // Three rows of wrapped labels can leave less than one layer visible.
        if (scrollLayers) {
            HorizontalScrollView commands = new HorizontalScrollView(activity);
            commands.setContentDescription(activity.getString(R.string.layer_commands));
            commands.setScrollbarFadingEnabled(false);
            commands.addView(tools);
            panel.addView(commands);
        } else {
            order = new LinearLayout(activity);
            actions = new LinearLayout(activity);
            panel.addView(tools);
            panel.addView(order);
            panel.addView(actions);
        }
        addPaint = action(tools, activity.getString(R.string.add_paint));
        style = action(tools, activity.getString(R.string.style));
        effects = action(tools, activity.getString(R.string.effects));
        effects.setId(R.id.effects);
        up = action(order, activity.getString(R.string.up));
        down = action(order, activity.getString(R.string.down));
        more = action(order, activity.getString(R.string.more));
        more.setId(R.id.more);
        more.setContentDescription(activity.getString(R.string.layer_actions));
        visibility = action(actions, activity.getString(R.string.hide));
        delete = action(actions, activity.getString(R.string.delete));
        addPaint.setId(R.id.add_paint);
        style.setId(R.id.style);
        up.setId(R.id.up);
        down.setId(R.id.down);
        visibility.setId(R.id.visibility);
        delete.setId(R.id.delete);
    }

    private Button action(LinearLayout row, String label) {
        Button button = new Button(row.getContext());
        button.setText(label);
        button.setAllCaps(false);
        button.setTextColor(new ColorStateList(
            new int[][]{{-android.R.attr.state_enabled}, {}}, new int[]{0xff98a6b8, Color.WHITE}));
        button.setMinHeight(Math.round(48 * row.getResources().getDisplayMetrics().density));
        button.setBackgroundResource(R.drawable.layer_control);
        button.setOnClickListener(this::edit);
        boolean scrolling = row.getParent() instanceof HorizontalScrollView;
        if (scrolling) button.setSingleLine();
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(
            scrolling ? ViewGroup.LayoutParams.WRAP_CONTENT : 0, ViewGroup.LayoutParams.WRAP_CONTENT, scrolling ? 0 : 1);
        int gap = Math.round(row.getResources().getDisplayMetrics().density * 2);
        params.setMargins(gap, gap, gap, gap);
        row.addView(button, params);
        return button;
    }

    boolean isOpen() { return panel.getVisibility() == View.VISIBLE; }
    String selectedId() { return selected; }
    void restoreSelection(String id) { selected = id; }

    void resetSelection() {
        selected = null;
        index = -1;
        surface.points = null;
        engine.tool = InkEngine.Tool.INK;
    }

    void open(String id) {
        if (surface.hasInput()) return;
        selected = id;
        index = -1;
        panel.setVisibility(View.VISIBLE);
        toggle.setContentDescription(activity.getString(R.string.close_layers));
        refresh();
        if (index >= 0) list.requestFocus();
    }

    boolean close() {
        if (!isOpen()) return false;
        if (surface.hasInput()) return true;
        panel.setVisibility(View.GONE);
        toggle.setContentDescription(activity.getString(R.string.open_layers));
        toggle.requestFocus();
        return true;
    }

    void refresh() {
        // Copies deliberately share layer IDs but can have different layer orders.
        String cel = engine.activeCel();
        if (activeCel != null && !cel.equals(activeCel)) resetSelection();
        activeCel = cel;
        addPaint.setEnabled(cel.isEmpty());
        int count = engine.layerCount();
        heading.setText(count == 0 ? activity.getString(R.string.no_layers) : panel.getResources().getString(R.string.layer_count, count));
        ((BaseAdapter) list.getAdapter()).notifyDataSetChanged();
        int current = selected == null ? -1 : engine.layerIndex(selected);
        boolean reveal = current < 0 || current != index;
        select(current < 0 ? count - 1 : current, current < 0);
        if (isOpen() && reveal && index >= 0) list.setSelection(count - 1 - index);
    }

    private void select(int layer, boolean activate) {
        index = layer;
        boolean active = index >= 0;
        selected = active ? engine.layerId(index) : null;
        engine.paintLayer = active && engine.isRaster(index) ? index : -1;
        if (surface.points != null && surface.points.targets(engine, index, selected)) {
            activity.dragPoints(index);
        } else if (activate || engine.paintLayer < 0 || surface.points != null) {
            activity.setTool(engine.paintLayer >= 0 ? InkEngine.Tool.PAINT : InkEngine.Tool.INK);
        }
        style.setEnabled(active);
        effects.setEnabled(active);
        more.setEnabled(active);
        if (active) list.setItemChecked(engine.layerCount() - 1 - index, true);
        else list.clearChoices();
        up.setEnabled(active && index < engine.layerCount() - 1);
        down.setEnabled(index > 0);
        visibility.setEnabled(active);
        visibility.setText(active && !engine.layerVisible(index) ? activity.getString(R.string.show) : activity.getString(R.string.hide));
        delete.setEnabled(active);
    }

    private void styleDialog() {
        String layer = selected;
        float before = engine.layerOpacity(index);
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        SeekBar opacity = activity.percentSlider(form, activity.getString(R.string.layer_opacity), before);
        Spinner blend = new Spinner(activity);
        blend.setContentDescription(activity.getString(R.string.blend_mode));
        blend.setAdapter(new ArrayAdapter<>(activity, android.R.layout.simple_spinner_dropdown_item,
            new String[]{activity.getString(R.string.blend_normal), activity.getString(R.string.blend_multiply), activity.getString(R.string.blend_screen), activity.getString(R.string.blend_darken), activity.getString(R.string.blend_lighten)}));
        blend.setSelection(engine.layerBlend(index));
        form.addView(blend);
        new AlertDialog.Builder(activity).setTitle(R.string.layer_style).setView(form)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, (dialog, which) -> {
                if (surface.hasInput() || !layer.equals(selected)) return;
                long revision = engine.revision();
                // Editing blend alone must preserve exact PSD opacity.
                float amount = opacity.getProgress() == Math.round(100 * before)
                    ? before : opacity.getProgress() / 100f;
                try {
                    engine.setLayerStyle(index, amount, blend.getSelectedItemPosition());
                    if (engine.revision() != revision) changed.run();
                } catch (IOException error) {
                    Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                }
            }).show();
    }

    private void effectsDialog() {
        String layer = selected;
        int count = engine.adjustmentCount(index);
        String[] names = { activity.getString(R.string.invert), activity.getString(R.string.desaturate),
            activity.getString(R.string.threshold), activity.getString(R.string.posterize),
            activity.getString(R.string.brightness_contrast), activity.getString(R.string.vibrance_50),
            activity.getString(R.string.exposure_up), activity.getString(R.string.exposure_down),
            activity.getString(R.string.shadows_highlights), activity.getString(R.string.warming_filter) };
        AlertDialog.Builder dialog = new AlertDialog.Builder(activity)
            .setTitle(activity.getString(R.string.adjustment_count, count))
            .setNegativeButton(R.string.cancel, null)
            .setItems(names, (choice, kind) -> {
                if (kind < 2) {
                    applyEffect(layer, kind, 0, 0);
                    return;
                }
                if (kind == 5) {
                    applyEffect(layer, 5, 50, 0);
                    return;
                }
                if (kind == 6 || kind == 7) {
                    applyEffect(layer, 6, kind == 6 ? 1 : -1, 0);
                    return;
                }
                if (kind == 8) {
                    applyEffect(layer, 7, 35, 20);
                    return;
                }
                if (kind == 9) {
                    applyEffect(layer, 8, 0xf49532, 25);
                    return;
                }
                LinearLayout form = new LinearLayout(activity);
                form.setOrientation(LinearLayout.VERTICAL);
                SeekBar amount = switch (kind) {
                    case 2 -> activity.slider(form, names[kind], 0, 255, 128, R.string.amount);
                    case 3 -> activity.slider(form, activity.getString(R.string.levels), 2, 256, 4, R.string.amount);
                    case 4 -> activity.slider(form, activity.getString(R.string.brightness), -100, 100, 0, R.string.amount);
                    default -> throw new IllegalArgumentException("Unknown adjustment");
                };
                SeekBar contrast = kind == 4
                    ? activity.slider(form, activity.getString(R.string.contrast), -100, 100, 0, R.string.amount) : null;
                new AlertDialog.Builder(activity).setTitle(names[kind]).setView(form)
                    .setNegativeButton(R.string.cancel, null)
                    .setPositiveButton(R.string.apply, (prompt, which) ->
                        applyEffect(layer, kind, amount.getProgress(), contrast == null ? 0 : contrast.getProgress()))
                    .show();
            });
        if (count > 0) dialog.setNeutralButton(R.string.clear_all, (prompt, which) -> applyEffect(layer, -1, 0, 0));
        dialog.show();
    }

    private void applyEffect(String layer, int kind, int value, int contrast) {
        if (surface.hasInput() || !layer.equals(selected)) return;
        try {
            if (kind < 0) engine.clearAdjustments(index);
            else engine.addAdjustment(index, kind, value, contrast);
            changed.run();
        } catch (IOException error) {
            Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private enum Region {
        MOVE(R.string.move_region, null), CLEAR(R.string.clear_region, null), COPY(R.string.copy_region, null),
        FLIP_HORIZONTAL(R.string.flip_horizontal, InkEngine.Transform.FLIP_HORIZONTAL),
        FLIP_VERTICAL(R.string.flip_vertical, InkEngine.Transform.FLIP_VERTICAL),
        ROTATE_CLOCKWISE(R.string.rotate_clockwise, InkEngine.Transform.ROTATE_CLOCKWISE),
        ROTATE_COUNTERCLOCKWISE(R.string.rotate_counterclockwise, InkEngine.Transform.ROTATE_COUNTERCLOCKWISE);

        final int title;
        final InkEngine.Transform transform;

        Region(int title, InkEngine.Transform transform) {
            this.title = title;
            this.transform = transform;
        }
    }

    private void layerActions() {
        Region[] regions = engine.paintLayer >= 0 && engine.layerVisible(index) ? Region.values() : new Region[0];
        boolean ink = !engine.isRaster(index) && engine.layerVisible(index);
        String[] choices = new String[2 + regions.length + (ink ? 2 : 0)];
        if (ink) {
            choices[2] = activity.getString(R.string.edit_points);
            choices[3] = activity.getString(R.string.drag_points);
        }
        choices[0] = activity.getString(R.string.rename);
        choices[1] = activity.getString(R.string.duplicate);
        for (int i = 0; i < regions.length; i++) choices[i + 2] = activity.getString(regions[i].title);
        String layer = selected;
        new AlertDialog.Builder(activity).setTitle(R.string.layer_actions)
            .setNegativeButton(R.string.cancel, null)
            .setItems(choices, (dialog, action) -> {
                if (surface.hasInput() || !layer.equals(selected)) return;
                if (action == 0) renameDialog(layer);
                else if (action == 1) {
                    try {
                        selected = engine.layerId(engine.duplicateLayer(index));
                        changed.run();
                    } catch (IOException error) {
                        Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                    }
                } else if (ink && action == 3) {
                    activity.dragPoints(index);
                } else if (ink) {
                    try {
                        PointDialog.show(activity, engine, index, changed);
                    } catch (IOException error) {
                        Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
                    }
                } else regionDialog(layer, regions[action - 2]);
            }).show();
    }

    private void renameDialog(String layer) {
        EditText name = new EditText(activity);
        name.setId(R.id.layer_name);
        name.setSingleLine(true);
        name.setContentDescription(activity.getString(R.string.rename));
        name.setText(engine.layerName(index));
        name.setSelectAllOnFocus(true);
        AlertDialog dialog = new AlertDialog.Builder(activity).setTitle(R.string.rename)
            .setView(name).setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, null).show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            if (surface.hasInput() || !layer.equals(selected)) return;
            try {
                long revision = engine.revision();
                engine.renameLayer(index, name.getText().toString());
                if (engine.revision() != revision) changed.run();
                dialog.dismiss();
            } catch (IOException error) {
                name.setError(error.getMessage());
            }
        });
    }

    private void regionDialog(String layer, Region action) {
        boolean rotate = action == Region.ROTATE_CLOCKWISE || action == Region.ROTATE_COUNTERCLOCKWISE;
        int[] labels = {R.string.region_x, R.string.region_y, R.string.region_width,
            R.string.region_height, R.string.region_dx, R.string.region_dy};
        int[] ids = {R.id.region_x, R.id.region_y, R.id.region_width, R.id.region_height,
            R.id.region_dx, R.id.region_dy};
        EditText[] fields = new EditText[action == Region.MOVE ? 6 : 4];
        LinearLayout form = new LinearLayout(activity);
        form.setOrientation(LinearLayout.VERTICAL);
        TextView bounds = new TextView(activity);
        bounds.setText(activity.getString(R.string.region_bounds, engine.width(), engine.height()));
        form.addView(bounds);
        if (rotate) {
            TextView anchor = new TextView(activity);
            anchor.setText(R.string.rotate_anchor);
            form.addView(anchor);
        }
        for (int i = 0; i < fields.length; i++) {
            LinearLayout row = new LinearLayout(activity);
            TextView label = new TextView(activity);
            label.setText(labels[i]);
            label.setLabelFor(ids[i]);
            row.addView(label, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
            EditText field = new EditText(activity);
            field.setId(ids[i]);
            field.setInputType(InputType.TYPE_CLASS_NUMBER | (i >= 4 ? InputType.TYPE_NUMBER_FLAG_SIGNED : 0));
            field.setSelectAllOnFocus(true);
            if (i != 2 && i != 3) field.setText(String.valueOf(0));
            row.addView(field, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
            fields[i] = field;
            form.addView(row);
        }
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(form);
        AlertDialog dialog = new AlertDialog.Builder(activity)
            .setTitle(action.title)
            .setView(scroll).setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, null).show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            if (surface.hasInput() || !layer.equals(selected)) return;
            int[] values = new int[fields.length];
            for (int i = 0; i < fields.length; i++) {
                try {
                    values[i] = Integer.parseInt(fields[i].getText().toString());
                } catch (NumberFormatException error) {
                    fields[i].setError(activity.getString(R.string.integer_required));
                    fields[i].requestFocus();
                    return;
                }
            }
            int x = values[0], y = values[1], width = values[2], height = values[3];
            int roomX = engine.width() - x, roomY = engine.height() - y;
            if (x < 0 || y < 0 || width <= 0 || height <= 0 || width > roomX || height > roomY) {
                int invalid = x < 0 || roomX <= 0 ? 0 : y < 0 || roomY <= 0 ? 1 : width <= 0 || width > roomX ? 2 : 3;
                fields[invalid].setError(activity.getString(R.string.region_invalid));
                fields[invalid].requestFocus();
                return;
            }
            if (rotate && (height > roomX || width > roomY)) {
                EditText invalid = fields[height > roomX ? 3 : 2];
                invalid.setError(activity.getString(R.string.rotation_invalid));
                invalid.requestFocus();
                return;
            }
            try {
                long revision = engine.revision();
                switch (action) {
                    case MOVE -> engine.moveRegion(index, x, y, width, height, values[4], values[5]);
                    case CLEAR -> engine.clearRegion(index, x, y, width, height);
                    case COPY -> selected = engine.layerId(engine.duplicateRegion(index, x, y, width, height));
                    default -> engine.transformRegion(index, x, y, width, height, action.transform.ordinal());
                }
                if (engine.revision() != revision) changed.run();
                dialog.dismiss();
            } catch (IOException error) {
                Toast.makeText(activity, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
    }

    void addRaster() {
        edit(addPaint);
    }

    private void edit(View button) {
        if (surface.hasInput()) return;
        boolean focused = button.hasFocus();
        try {
            if (button == more) {
                layerActions();
                return;
            }
            if (button == effects) {
                effectsDialog();
                return;
            }
            if (button == style) {
                styleDialog();
                return;
            }
            if (button == addPaint) {
                selected = engine.layerId(engine.newRaster());
                activity.setTool(InkEngine.Tool.PAINT);
            } else if (button == up) engine.moveLayer(index, index + 1);
            else if (button == down) engine.moveLayer(index, index - 1);
            else if (button == visibility) engine.toggleLayer(index);
            else {
                engine.deleteLayer(index);
                selected = engine.layerCount() == 0 ? null : engine.layerId(Math.max(0, index - 1));
                if (selected != null && engine.isRaster(Math.max(0, index - 1))) activity.setTool(InkEngine.Tool.PAINT);
            }
            changed.run();
            if (focused && !button.isEnabled()) {
                if (index >= 0) list.requestFocus();
                else toggle.requestFocus();
            }
        } catch (IOException error) {
            Toast.makeText(panel.getContext(), error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }
}
