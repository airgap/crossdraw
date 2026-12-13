package app.crossdraw.inkpreview;

import android.app.Activity;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.text.TextUtils;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.CheckedTextView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;

final class LayerPanel {
    private final InkEngine engine;
    private final InkView surface;
    private final Runnable changed;
    private final Button toggle, up, down, visibility, delete;
    private final TextView heading;
    private final ListView list;
    private final LinearLayout panel;
    private String selected;
    private int index = -1;

    LayerPanel(Activity activity, InkEngine engine, InkView surface, Runnable changed,
               Button toggle, LinearLayout workspace, boolean stacked) {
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
        list.setContentDescription("Ink layers, top first");
        list.setChoiceMode(ListView.CHOICE_MODE_SINGLE);
        list.setAdapter(new BaseAdapter() {
            @Override public int getCount() { return engine.layerCount(); }
            @Override public String getItem(int position) {
                int layer = getCount() - 1 - position;
                String name = engine.layerName(layer);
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
        list.setOnItemClickListener((parent, row, position, id) -> select(engine.layerCount() - 1 - position));
        panel.addView(list, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        LinearLayout order = new LinearLayout(activity);
        panel.addView(order);
        up = action(order, "Up");
        down = action(order, "Down");
        LinearLayout actions = new LinearLayout(activity);
        panel.addView(actions);
        visibility = action(actions, "Hide");
        delete = action(actions, "Delete");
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

    void resetSelection() { selected = null; }

    void open(String id) {
        if (surface.hasInput()) return;
        selected = id;
        index = -1;
        panel.setVisibility(View.VISIBLE);
        toggle.setContentDescription("Close layers");
        refresh();
        if (index >= 0) list.requestFocus();
    }

    boolean close() {
        if (!isOpen()) return false;
        if (surface.hasInput()) return true;
        panel.setVisibility(View.GONE);
        toggle.setContentDescription("Open layers");
        toggle.requestFocus();
        return true;
    }

    void refresh() {
        if (!isOpen()) return;
        int count = engine.layerCount();
        heading.setText(count == 0 ? "No ink layers" : panel.getResources().getString(R.string.layer_count, count));
        ((BaseAdapter) list.getAdapter()).notifyDataSetChanged();
        int current = selected == null ? -1 : engine.layerIndex(selected);
        boolean reveal = current < 0 || current != index;
        select(current < 0 ? count - 1 : current);
        if (reveal && index >= 0) list.setSelection(count - 1 - index);
    }

    private void select(int layer) {
        index = layer;
        boolean active = index >= 0;
        selected = active ? engine.layerId(index) : null;
        if (active) list.setItemChecked(engine.layerCount() - 1 - index, true);
        else list.clearChoices();
        up.setEnabled(active && index < engine.layerCount() - 1);
        down.setEnabled(index > 0);
        visibility.setEnabled(active);
        visibility.setText(active && !engine.layerVisible(index) ? "Show" : "Hide");
        delete.setEnabled(active);
    }

    private void edit(View button) {
        if (surface.hasInput()) return;
        boolean focused = button.hasFocus();
        try {
            if (button == up) engine.moveLayer(index, index + 1);
            else if (button == down) engine.moveLayer(index, index - 1);
            else if (button == visibility) engine.toggleLayer(index);
            else {
                engine.deleteLayer(index);
                selected = engine.layerCount() == 0 ? null : engine.layerId(Math.max(0, index - 1));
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
