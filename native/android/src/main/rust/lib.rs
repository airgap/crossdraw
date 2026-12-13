use crossdraw_engine::{Drawing, Recovery};
use jni::objects::{JByteBuffer, JObject, JString};
use jni::sys::{jboolean, jbyteArray, jfloat, jint, jlong, jstring};
use jni::JNIEnv;
use std::error::Error;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn with_drawing<T: Default>(
    env: &JNIEnv,
    owner: JObject,
    operation: impl FnOnce(&mut Drawing) -> Result<T>,
) -> T {
    let result = match env.get_rust_field::<_, _, Drawing>(owner, "handle") {
        Ok(mut drawing) => operation(&mut drawing),
        Err(error) => Err(error.into()),
    };
    match result {
        Ok(value) => value,
        Err(error) => {
            // JNI allocation failures can already have raised OutOfMemoryError.
            if !env
                .exception_check()
                .expect("cannot inspect pending exception")
            {
                env.throw_new("java/io/IOException", error.to_string())
                    .expect("cannot report engine error to Android");
            }
            T::default()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_create(
    env: JNIEnv,
    owner: JObject,
    width: jint,
    height: jint,
) {
    let drawing = Drawing::new(width as u32, height as u32).expect("invalid preview dimensions");
    env.set_rust_field(owner, "handle", drawing)
        .expect("cannot attach drawing");
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_close(env: JNIEnv, owner: JObject) {
    if env
        .get_field(owner, "recovery", "J")
        .and_then(|v| v.j())
        .expect("missing recovery field")
        != 0
    {
        env.take_rust_field::<_, _, Recovery>(owner, "recovery")
            .expect("cannot release draft lock");
    }
    env.take_rust_field::<_, _, Drawing>(owner, "handle")
        .expect("cannot release drawing");
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_begin(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.begin(x, y, pressure);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginErase(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.begin_erase(x, y);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_revision(
    env: JNIEnv,
    owner: JObject,
) -> jlong {
    with_drawing(&env, owner, |d| Ok(d.revision() as jlong))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_push(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.push(x, y, pressure);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_end(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.end().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_cancel(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.cancel();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_undo(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.undo();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_redo(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.redo();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_canUndo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.can_undo().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_canRedo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.can_redo().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_render(
    env: JNIEnv,
    owner: JObject,
    rgba: JByteBuffer,
) {
    with_drawing(&env, owner, |d| {
        let buffer = env.get_direct_buffer_address(rgba)?;
        if buffer.len() != d.pixels().len() {
            return Err("Bitmap dimensions differ from the drawing".into());
        }
        buffer.copy_from_slice(d.pixels());
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_encode(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| {
        let bytes = d.encode()?;
        if !d.matches_project(&Drawing::decode(&bytes)?) {
            return Err("Saved copy does not match all ink layers".into());
        }
        Ok(env.byte_array_from_slice(&bytes)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_decode(
    env: JNIEnv,
    owner: JObject,
    bytes: jbyteArray,
) {
    with_drawing(&env, owner, |d| {
        let next = Drawing::decode(&env.convert_byte_array(bytes)?)?;
        if (next.width(), next.height()) != (d.width(), d.height()) {
            return Err("Incompatible preview dimensions".into());
        }
        *d = next;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_setBrush(
    env: JNIEnv,
    owner: JObject,
    rgb: jint,
    diameter: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.set_brush(rgb as u32, diameter)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_png(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| Ok(env.byte_array_from_slice(&d.png()?)?))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_svg(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| Ok(env.byte_array_from_slice(&d.svg()?)?))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openRecovery<'a>(
    env: JNIEnv<'a>,
    owner: JObject<'a>,
    directory: JString<'a>,
) -> jboolean {
    with_drawing(&env, owner, |d| {
        let path: String = env.get_string(directory)?.into();
        let store = Recovery::open(Path::new(&path))?;
        let draft = store.restore()?;
        if let Some(next) = &draft {
            if (next.width(), next.height()) != (d.width(), d.height()) {
                return Err("Incompatible recovery dimensions".into());
            }
        }
        env.set_rust_field(owner, "recovery", store)?;
        if let Some(next) = draft {
            *d = next;
            return Ok(true.into());
        }
        Ok(false.into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_checkpoint(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |d| {
        env.get_rust_field::<_, _, Recovery>(owner, "recovery")?
            .checkpoint(d)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_clearRecovery(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |_| {
        env.get_rust_field::<_, _, Recovery>(owner, "recovery")?
            .clear()?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_brushColor(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.brush().0 as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_brushSize(
    env: JNIEnv,
    owner: JObject,
) -> jfloat {
    with_drawing(&env, owner, |d| Ok(d.brush().1))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerCount(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.layer_count() as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerId(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jstring {
    with_drawing(&env, owner, |d| {
        let id = d.layer_id(index as usize).ok_or("No such ink layer")?;
        Ok(env.new_string(id)?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerIndex(
    env: JNIEnv,
    owner: JObject,
    id: JString,
) -> jint {
    with_drawing(&env, owner, |d| {
        let id: String = env.get_string(id)?.into();
        Ok((0..d.layer_count())
            .find(|&i| d.layer_id(i) == Some(&id))
            .map_or(-1, |i| i as jint))
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerName(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jstring {
    with_drawing(&env, owner, |d| {
        let name = d.layer_name(index as usize).ok_or("No such ink layer")?;
        Ok(env.new_string(name)?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerVisible(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jboolean {
    with_drawing(&env, owner, |d| {
        Ok(d.layer_visible(index as usize)
            .ok_or("No such ink layer")?
            .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_toggleLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.toggle_layer(index as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_moveLayer(
    env: JNIEnv,
    owner: JObject,
    from: jint,
    to: jint,
) {
    with_drawing(&env, owner, |d| {
        d.move_layer(from as usize, to as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_deleteLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.delete_layer(index as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerRgb(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.layer_rgb(index as usize).ok_or("No such ink layer")? as jint)
    })
}
