package app.crossdraw.inkpreview;

import android.app.AlertDialog;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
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
    private final Button toggle, up, down, visibility, delete, style, effects, addPaint;
    private final TextView heading;
    private final ListView list;
    private final LinearLayout panel;
    private String selected;
    private int index = -1;

    LayerPanel(MainActivity activity, InkEngine engine, InkView surface, Runnable changed,
               Button toggle, LinearLayout workspace, boolean stacked) {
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
        panel.addView(tools);
        addPaint = action(tools, activity.getString(R.string.add_paint));
        style = action(tools, activity.getString(R.string.style));
        effects = action(tools, activity.getString(R.string.effects));
        effects.setId(R.id.effects);
        LinearLayout order = new LinearLayout(activity);
        panel.addView(order);
        up = action(order, activity.getString(R.string.up));
        down = action(order, activity.getString(R.string.down));
        LinearLayout actions = new LinearLayout(activity);
        panel.addView(actions);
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
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1);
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
        if (activate || engine.paintLayer < 0) {
            activity.setTool(engine.paintLayer >= 0 ? InkEngine.Tool.PAINT : InkEngine.Tool.INK);
        }
        style.setEnabled(active);
        effects.setEnabled(active);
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
            activity.getString(R.string.brightness_contrast) };
        AlertDialog.Builder dialog = new AlertDialog.Builder(activity)
            .setTitle(activity.getString(R.string.adjustment_count, count))
            .setNegativeButton(R.string.cancel, null)
            .setItems(names, (choice, kind) -> {
                if (kind < 2) {
                    applyEffect(layer, kind, 0, 0);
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

    void addRaster() {
        edit(addPaint);
    }

    private void edit(View button) {
        if (surface.hasInput()) return;
        boolean focused = button.hasFocus();
        try {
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
