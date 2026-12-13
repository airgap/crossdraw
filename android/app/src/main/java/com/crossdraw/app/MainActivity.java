package com.crossdraw.app;

import android.os.Bundle;
import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    @Override
    protected void onCreate(Bundle state) {
        registerPlugin(ArtworkFiles.class);
        super.onCreate(state);
    }
}
