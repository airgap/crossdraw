use std::cell::Cell;
use std::ffi::OsString;

thread_local! {
    // The Gravitas UI and its reactive state share a single thread.
    static SPANISH: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn init() {
    SPANISH.set(spanish(
        ["LC_ALL", "LC_MESSAGES", "LANG"].map(std::env::var_os),
        std::env::var_os("LANGUAGE"),
    ));
}

pub(super) fn in_spanish() -> bool {
    SPANISH.get()
}

fn spanish(values: [Option<OsString>; 3], preferences: Option<OsString>) -> bool {
    let Some(locale) = values
        .iter()
        .flatten()
        .find(|value| !value.is_empty())
        .and_then(|value| value.to_str())
    else {
        return false;
    };
    if matches!(locale.split(['.', '@']).next(), Some("C" | "POSIX")) {
        return false;
    }
    let choices = preferences.as_deref().and_then(|s| s.to_str());
    for value in choices
        .into_iter()
        .flat_map(|s| s.split(':'))
        .chain([locale])
    {
        let language = value.split(['_', '-', '.', '@']).next().unwrap();
        if language.eq_ignore_ascii_case("es") {
            return true;
        }
        if language.eq_ignore_ascii_case("en") || matches!(language, "C" | "POSIX") {
            return false;
        }
    }
    false
}

// Keep unknown engine diagnostics intact, including any file or layer details.
pub(super) fn edit_error(message: &str) -> &str {
    if !in_spanish() {
        return message;
    }
    match message {
        "Moves must be finite and keep the layer within ±65536" => {
            "El movimiento debe mantener la capa entre −65536 y 65536"
        }
        "Move would exceed the project size limit" => {
            "El movimiento superaría el tamaño máximo del proyecto"
        }
        "Coordinates must be finite numbers within ±65536" => {
            "Los valores deben ser números finitos entre −65536 y 65536"
        }
        "Snapping needs the artboard's numeric x, y, width and height" => {
            "El ajuste requiere coordenadas y dimensiones de la mesa de trabajo"
        }
        "Snapping supports translated layers in untransformed groups only" => {
            "El ajuste solo admite capas desplazadas en grupos sin transformar"
        }
        "Artboard guides must hold horizontal and vertical lists of numbers" => {
            "Las guías horizontales y verticales de la mesa deben ser listas de números"
        }
        "Cannot split a curve with extra segment data" => {
            "No se puede dividir una curva con datos de segmento adicionales"
        }
        "Splitting this styled or transformed curve could change its appearance" => {
            "Dividir esta curva con estilo o transformación podría cambiar su aspecto"
        }
        "Copying this cel would exceed the 8 MiB pixel budget" => {
            "Copiar este cuadro superaría el límite de 8 MiB de píxeles"
        }
        "Copying this cel would exceed the document layer or point limit" => {
            "Copiar este cuadro superaría el límite de capas o puntos del documento"
        }
        "Frame duration must be 0 to 600000 ms" => {
            "La duración del cuadro debe ser de 0 a 600000 ms"
        }
        "Choose a frame duration from 20 to 600000 ms" => {
            "Elige una duración de cuadro de 20 a 600000 ms"
        }
        "Choose posterize levels from 2 to 256" => "Elige de 2 a 256 niveles de posterización",
        "Choose a threshold from 0 to 255" => "Elige un umbral de 0 a 255",
        "Choose brightness and contrast from -100 to 100" => {
            "Elige un brillo y un contraste de -100 a 100"
        }
        "Choose shadows and highlights from -100 to 100" => "Elige sombras y luces de -100 a 100",
        "Choose a photo filter color from #000000 to #ffffff and density from 0 to 100" => {
            "Elige un color de filtro de #000000 a #ffffff y una densidad de 0 a 100"
        }
        "This preview supports four adjustments per layer" => {
            "Esta versión admite cuatro ajustes por capa"
        }
        "Choose black and white hue values from -200 to 300" => {
            "Elige valores de blanco y negro de −200 a 300"
        }
        "The panel would exceed the project size limit" => {
            "La viñeta superaría el límite de tamaño del proyecto"
        }
        "Choose a static artboard with a unique ID" => {
            "Elige una mesa estática con un identificador único"
        }
        "Invalid document resolution" => "Resolución de documento no válida",
        "Not a PNG file" => "El archivo no es un PNG",
        "Use a static, 8-bit sRGB PNG without a profile or orientation metadata" => {
            "Usa un PNG sRGB estático de 8 bits sin perfil ni datos de orientación"
        }
        _ => message,
    }
}

macro_rules! tr {
    ($en:tt) => {
        if crate::locale::in_spanish() {
            es!($en)
        } else {
            $en
        }
    };
}

// Both templates stay at the call site so format! can check captured arguments in each.
macro_rules! translated {
    ($en:literal, $es:literal $(, $arg:expr)* $(,)?) => {
        if crate::locale::in_spanish() {
            format!($es $(, $arg)*)
        } else {
            format!($en $(, $arg)*)
        }
    };
}

macro_rules! es {
    ("Unavailable") => {"No disponible"};
    ("Off") => {"No"};
    ("Drag cancelled. The point is unchanged.") => {"Arrastre cancelado. El punto no cambió."};
    ("Coordinates reset.") => {"Coordenadas restablecidas."};
    ("No curve changes to save.") => {"No hay cambios de curva que guardar."};
    ("Snapping applies only to drags.") => {"El ajuste solo se aplica al arrastrar."};
    ("Pixels") => {"Píxeles"};
    ("Grid 10 px") => {"Cuadrícula 10 px"};
    ("Guides") => {"Guías"};
    ("Board edges & center") => {"Bordes y centro"};
    ("Save a copy to keep this curve. No draft recovery.") => {"Guarda una copia de la curva. No se puede recuperar el borrador."};
    ("Drag a point or use 1–3 and the arrow keys. Layer coordinates.") => {"Arrastra un punto o usa 1–3 y las flechas. Coordenadas de capa."};
    ("Apply or reset the coordinates first.") => {"Primero aplica o restablece las coordenadas."};
    ("Save a copy or undo the changes before switching curves.") => {"Guarda una copia o deshaz los cambios antes de cambiar de curva."};
    ("Enter numeric X and Y coordinates.") => {"Introduce valores numéricos para X e Y."};
    ("No editable cubic curves on unlocked static boards.") => {"No hay curvas cúbicas editables en mesas estáticas desbloqueadas."};
    ("Save a copy or choose Discard & Return to lose the curve changes.") => {"Guarda una copia o elige Descartar y volver para perder los cambios."};
    ("Curve copy saved and verified") => {"Copia de la curva guardada y verificada"};
    ("Cubic curve") => {"Curva cúbica"};
    ("Next curve") => {"Siguiente"};
    ("Previous curve") => {"Anterior"};
    ("Control 1") => {"Control 1"};
    ("Control 2") => {"Control 2"};
    ("End anchor") => {"Ancla final"};
    ("Curve X") => {"Curva X"};
    ("Curve Y") => {"Curva Y"};
    ("Apply") => {"Aplicar"};
    ("Open curves") => {"Abrir curvas"};
    ("Save curve") => {"Guardar curva"};
    ("Edit curve in copy…") => {"Editar curva en copia…"};
    ("Save curve in a new Crossdraw copy") => {"Guardar curva en una copia de Crossdraw"};
    ("Save split curve in a new Crossdraw copy") => {"Guardar curva dividida en una copia de Crossdraw"};
    ("Split copy…") => {"Dividir copia…"};
    ("Split copy saved. Current curve and history retained.") => {"Copia dividida guardada. Se conserva la curva y su historial."};
    ("Split at halfway in a separate file. Keep editing this curve.") => {"Dividir por la mitad en otro archivo y seguir editando esta curva."};
    ("Select a paint layer or press V for vector ink") => {"Selecciona una capa de pintura o pulsa V para tinta vectorial"};
    ("Adjust pressure, texture and spacing") => {"Ajustar presión, textura y espacio"};
    ("Custom tip…") => {"Punta especial…"};
    ("Brush tip…") => {"Punta de pincel…"};
    ("Custom brush tip active") => {"Punta especial activada"};
    ("Classic brush active") => {"Pincel clásico activado"};
    ("No texture") => {"Sin textura"};
    ("Noise") => {"Ruido"};
    ("Canvas") => {"Lienzo"};
    ("Brick") => {"Ladrillo"};
    ("Burlap") => {"Arpillera"};
    ("Crosshatch") => {"Trama cruzada"};
    ("Light") => {"Suave"};
    ("Linear") => {"Lineal"};
    ("Heavy") => {"Firme"};
    ("Texture") => {"Textura"};
    ("Spacing ×") => {"Espacio ×"};
    ("Spacing in brush diameters") => {"Espacio en diámetros del pincel"};
    ("Smooth %") => {"Suavizar %"};
    ("Stroke smoothing") => {"Suavizado del trazo"};
    ("Tilt %") => {"Inclinación %"};
    ("Tilt boost") => {"Aumento por inclinación"};
    ("Texture scale") => {"Escala de textura"};
    ("Depth %") => {"Intensidad %"};
    ("Texture depth") => {"Intensidad de textura"};
    ("Apply tip") => {"Aplicar punta"};
    ("Classic brush") => {"Pincel clásico"};
    ("Spacing above 0 through 2, smoothing 0–90%, tilt and depth 0–100%, scale 10–1000%") => {"Espacio mayor que 0 hasta 2, suavizado 0–90 %, inclinación e intensidad 0–100 %, escala 10–1000 %"};
    ("New RGB mixer") => {"Nueva mezcla RGB"};
    ("New gray mixer") => {"Nueva mezcla gris"};
    ("New black and white") => {"Nuevo blanco y negro"};
    ("Channel mixer…") => {"Mezclar canales…"};
    ("Red") => {"Rojo"};
    ("Green") => {"Verde"};
    ("Blue") => {"Azul"};
    ("Gray") => {"Gris"};
    ("Reds") => {"Rojos"};
    ("Greens") => {"Verdes"};
    ("Blues") => {"Azules"};
    ("Cyans") => {"Cianes"};
    ("Magentas") => {"Magentas"};
    ("Yellows") => {"Amarillos"};
    ("Input weights · Red / Green / Blue") => {"Pesos de entrada · Rojo / Verde / Azul"};
    ("Hue adjustments · −200 to 300%") => {"Ajuste de tonos · de −200 a 300 %"};
    ("Update mixer") => {"Actualizar mezcla"};
    ("Choose the mixer again for this layer") => {"Vuelve a elegir la mezcla para esta capa"};
    ("Enter finite numbers in the mixer") => {"Introduce números finitos en el mezclador"};
    ("Back to FX") => {"Volver a efectos"};
    ("Hand and zoom (H)") => {"Mano y zoom (H)"};
    ("Zoom to selection") => {"Zoom a selección"};
    ("Zoom as a percentage of fit") => {"Zoom como porcentaje del ajuste"};
    ("Apply zoom") => {"Aplicar zoom"};
    ("Fit the selected area, polygon or layer (Ctrl+Shift+0)") => {"Ajustar al área, polígono o capa seleccionada (Ctrl+Mayús+0)"};
    ("Enter a zoom between 100% and 1600%") => {"Introduce un zoom entre 100% y 1600%"};
    ("Selection has no visible bounds") => {"La selección no tiene límites visibles"};
    ("Add at least three lasso points") => {"Añade al menos tres puntos al lazo"};
    ("Zoom applied") => {"Zoom aplicado"};
    ("Replace embedded PNGs…") => {"Reemplazar PNG incrustados…"};
    ("Refresh linked PNGs…") => {"Actualizar PNG vinculados…"};
    ("Refresh PNG…") => {"Actualizar PNG…"};
    ("Linked PNGs") => {"PNG vinculados"};
    ("Open linked images") => {"Abrir imágenes vinculadas"};
    ("Cached PNG preview") => {"Vista previa del PNG almacenado"};
    ("Choose the named PNG. Undo and Redo follow refresh order.") => {"Elige el PNG indicado. Deshacer y Rehacer siguen el orden de actualización."};
    ("No refreshable linked PNGs on unlocked static sRGB boards.") => {"No hay PNG vinculados actualizables en mesas estáticas sRGB desbloqueadas."};
    ("Cached pixels and PNG digest already match.") => {"Los píxeles y el resumen del PNG ya coinciden."};
    ("Refresh history full. Save a copy before continuing.") => {"Historial de actualización lleno. Guarda una copia para continuar."};
    ("Embedded PNGs") => {"PNG incrustados"};
    ("Replace PNG") => {"Reemplazar PNG"};
    ("Replace PNG…") => {"Reemplazar PNG…"};
    ("Choose a replacement PNG") => {"Elige un PNG de reemplazo"};
    ("Open embedded images") => {"Abrir imágenes incrustadas"};
    ("Save images") => {"Guardar imágenes"};
    ("Save images in a new Crossdraw copy") => {"Guardar imágenes en una copia nueva de Crossdraw"};
    ("Save a copy to keep all image changes") => {"Guarda una copia para conservar todos los cambios de imagen"};
    ("Images match the original") => {"Las imágenes coinciden con el original"};
    ("No editable embedded PNGs on unlocked static sRGB boards.") => {"No hay PNG incrustados editables en mesas estáticas sRGB desbloqueadas."};
    ("Choose a PNG with matching dimensions. Undo and Redo affect only this image.") => {"Elige un PNG del mismo tamaño. Deshacer y Rehacer solo afectan a esta imagen."};
    ("Identical pixels. Image history is unchanged.") => {"Píxeles idénticos. Se conserva el historial de esta imagen."};
    ("Image copy saved and verified") => {"Copia con imágenes guardada y verificada"};
    ("Save a copy or choose Discard & Return to lose all image changes.") => {"Guarda una copia o elige Descartar y volver para perder todos los cambios de imagen."};
    ("Previous image") => {"Imagen anterior"};
    ("Next image") => {"Imagen siguiente"};
    ("Undo image") => {"Deshacer imagen"};
    ("Redo image") => {"Rehacer imagen"};
    ("Embedded PNG preview") => {"Vista previa del PNG incrustado"};
    ("Source pixels before filters and warps. Image edits have no crash recovery.") => {"Píxeles sin filtros ni deformaciones. Los cambios no se recuperan tras un cierre inesperado."};
    ("Nudge left") => {"A la izquierda"};
    ("Nudge right") => {"A la derecha"};
    ("Nudge up") => {"Hacia arriba"};
    ("Nudge down") => {"Hacia abajo"};
    ("Move in parent coordinates. Arrows move 1 unit, Shift+arrows move 10.") => {"Mover en las coordenadas del contenedor. Las flechas mueven 1 unidad y Mayús+flechas mueven 10."};
    ("Position unavailable") => {"Posición no disponible"};
    ("Open layers") => {"Abrir capas"};
    ("Save panel") => {"Guardar viñeta"};
    ("Save panel copy…") => {"Copia con viñeta…"};
    ("Save a new panel in a Crossdraw copy") => {"Guardar una viñeta nueva en una copia de Crossdraw"};
    ("Panel copy saved. Use Edit lettering in copy on that file.") => {"Copia con viñeta guardada. Usa Editar rotulación en copia con ese archivo."};
    ("Add a comic panel with lettering to this board in a separate copy.") => {"Añadir una viñeta con texto a esta mesa en una copia aparte."};
    ("Save layers") => {"Guardar capas"};
    ("Edit layers in copy…") => {"Editar capas en copia…"};
    ("Save layers in a new Crossdraw copy") => {"Guardar las capas en una copia nueva de Crossdraw"};
    ("Unsaved layer changes") => {"Cambios de capas sin guardar"};
    ("Layers match the original") => {"Las capas coinciden con el original"};
    ("Choose a layer number in the displayed range") => {"Elige un número de capa del intervalo mostrado"};
    ("Enter an opacity from 0 to 100") => {"Introduce una opacidad de 0 a 100"};
    ("No editable layers on static boards") => {"No hay capas editables en las mesas de trabajo estáticas"};
    ("Opacity input reset") => {"Se restableció la opacidad"};
    ("Open a layer source first") => {"Primero abre un archivo con capas"};
    ("Apply a layer change before saving") => {"Aplica un cambio de capa antes de guardar"};
    ("Layer copy saved and verified") => {"Copia de capas guardada y verificada"};
    ("Hide layer") => {"Ocultar capa"};
    ("Show layer") => {"Mostrar capa"};
    ("No editable opacity on this layer") => {"Esta capa no tiene una opacidad editable"};
    ("Opacity (%)") => {"Opacidad (%)"};
    ("Layer opacity (%)") => {"Opacidad de capa (%)"};
    ("Apply opacity") => {"Aplicar opacidad"};
    ("Reset input") => {"Restablecer valor"};
    ("Static layers only. No preview or crash recovery. Your source file stays unchanged.") => {"Solo capas estáticas. Sin vista previa ni recuperación. El original se conserva."};
    ("Previous layer") => {"Capa anterior"};
    ("Next layer") => {"Capa siguiente"};
    ("Layer number") => {"Número de capa"};
    ("Go") => {"Ir"};
    ("Finish or reset the opacity input before saving") => {"Aplica o restablece la opacidad antes de guardar"};
    ("Workspace") => {"Espacio de trabajo"};
    ("Workspace saved") => {"Diseño guardado"};
    ("Layers left") => {"Capas a la izq."};
    ("Layers right") => {"Capas a la der."};
    ("Tools top") => {"Barra arriba"};
    ("Tools bottom") => {"Barra abajo"};
    ("Rail off") => {"Sin riel"};
    ("Rail left") => {"Riel izq."};
    ("Rail right") => {"Riel der."};
    ("Reset layout") => {"Restablecer"};
    ("Switch the side of the Layers panel") => {"Cambiar de lado el panel de capas"};
    ("Switch the toolbar between top and bottom") => {"Mover la barra de herramientas arriba o abajo"};
    ("Cycle the thumb rail through left, right and off") => {"Poner el riel a la izquierda, a la derecha u ocultarlo"};
    ("Size +") => {"Grosor +"};
    ("Size −") => {"Grosor −"};
    ("Zoom +") => {"Zoom +"};
    ("Zoom −") => {"Zoom −"};
    ("Fit view") => {"Ajustar"};
    ("Thumb rail") => {"Riel lateral"};
    ("+ Paint") => {"+ Pintura"};
    ("1 point") => {"1 punto"};
    ("90° left") => {"90° izquierda"};
    ("90° right") => {"90° derecha"};
    ("A lasso can have at most 2048 points") => {"Un lazo puede tener como máximo 2048 puntos"};
    ("A maximum of 12 presets can be stored") => {"Se pueden guardar hasta 12 preajustes"};
    ("Active duration") => {"Duración activa"};
    ("Add a vertex at these coordinates, or click the canvas") => {"Añade un vértice en estas coordenadas o haz clic en el lienzo"};
    ("Add effect") => {"Añadir efecto"};
    ("Add point") => {"Añadir punto"};
    ("Adjust colors on the selected layer") => {"Ajustar los colores de la capa seleccionada"};
    ("Allow connected colors within this difference from the starting pixel.") => {"Permite colores conectados dentro de esta diferencia respecto al píxel inicial."};
    ("Animated GIF") => {"GIF animado"};
    ("Animated GIF · White background") => {"GIF animado · Fondo blanco"};
    ("Animated PNG") => {"PNG animado"};
    ("Animated PNG · White background") => {"PNG animado · Fondo blanco"};
    ("Append this visibility and opacity setting for each layer") => {"Añadir este ajuste de visibilidad y opacidad para cada capa"};
    ("Apply ink") => {"Aplicar tinta"};
    ("Apply keys") => {"Aplicar atajos"};
    ("Apply name") => {"Aplicar nombre"};
    ("Apply style") => {"Aplicar estilo"};
    ("Area offset X") => {"Desplazamiento X del área"};
    ("Area offset Y") => {"Desplazamiento Y del área"};
    ("Back") => {"Atrás"};
    ("Back to artwork") => {"Volver a la obra"};
    ("Back to drawing") => {"Volver al dibujo"};
    ("Back up and reset") => {"Respaldar y restablecer"};
    ("Blend") => {"Mezcla"};
    ("Bridge horizontal or vertical gaps up to this many pixels.") => {"Cierra huecos horizontales o verticales de hasta esta cantidad de píxeles."};
    ("Bridge horizontal or vertical gaps up to this many pixels. Above 0 compares visible layers on a transparent background.") => {"Cierra huecos horizontales o verticales de hasta esta cantidad de píxeles. Por encima de 0 compara las capas visibles sobre un fondo transparente."};
    ("Brightness") => {"Brillo"};
    ("Brightness / contrast") => {"Brillo / contraste"};
    ("Brightness value") => {"Valor de brillo"};
    ("Brush") => {"Pincel"};
    ("Brush diameter") => {"Diámetro del pincel"};
    ("Brush softness") => {"Suavidad del pincel"};
    ("Cancel") => {"Cancelar"};
    ("Capture") => {"Capturar"};
    ("Capture a frame first") => {"Primero captura un cuadro"};
    ("Change the lettering before saving a copy") => {"Cambia la rotulación antes de guardar una copia"};
    ("Choose a new filename ending in .crow") => {"Elige un nombre de archivo nuevo que termine en .crow"};
    ("Choose a saved preset") => {"Elige un preajuste guardado"};
    ("Choose an uncompressed Crossdraw v3 file") => {"Elige un archivo Crossdraw v3 sin comprimir"};
    ("Clear") => {"Borrar"};
    ("Clear animation and keep only the active artwork?") => {"¿Borrar la animación y conservar solo la obra activa?"};
    ("Clear area") => {"Borrar área"};
    ("Clear effects") => {"Borrar efectos"};
    ("Clear frames") => {"Borrar cuadros"};
    ("Clipboard unavailable") => {"Portapapeles no disponible"};
    ("Clockwise around the page center") => {"En sentido horario alrededor del centro de la página"};
    ("Clockwise degrees") => {"Grados en sentido horario"};
    ("Close") => {"Cerrar"};
    ("Confirm clear") => {"Confirmar borrado"};
    ("Confirm delete") => {"Confirmar eliminación"};
    ("Contrast") => {"Contraste"};
    ("Contrast value") => {"Valor de contraste"};
    ("Copy PNG") => {"Copiar PNG"};
    ("Copy and clear the enclosed pixels (Ctrl+X)") => {"Copiar y borrar los píxeles encerrados (Ctrl+X)"};
    ("Copy area") => {"Copiar área"};
    ("Copy frame") => {"Copiar cuadro"};
    ("Copy lasso") => {"Copiar lazo"};
    ("Copy saved and verified") => {"Copia guardada y verificada"};
    ("Copy the enclosed pixels (Ctrl+C)") => {"Copiar los píxeles encerrados (Ctrl+C)"};
    ("Copy the selected pixels in place to a new paint layer") => {"Copiar los píxeles seleccionados en su lugar a una nueva capa de pintura"};
    ("Copy to layer") => {"Copiar a capa"};
    ("Copy visible artwork with transparency (Ctrl+C)") => {"Copiar la obra visible con transparencia (Ctrl+C)"};
    ("Curve") => {"Curva"};
    ("Cut cancelled. Pixels kept. The clipboard may contain a copy.") => {"Corte cancelado. Se conservaron los píxeles. Puede que el portapapeles contenga una copia."};
    ("Cut lasso") => {"Cortar lazo"};
    ("Darken") => {"Oscurecer"};
    ("Delete") => {"Eliminar"};
    ("Delete frame") => {"Eliminar cuadro"};
    ("Delete selected layer (Delete)") => {"Eliminar capa seleccionada (Supr)"};
    ("Density %") => {"Densidad %"};
    ("Desaturate") => {"Desaturar"};
    ("Disable mask") => {"Desactivar máscara"};
    ("Discard & Close") => {"Descartar y cerrar"};
    ("Discard & Load") => {"Descartar y cargar"};
    ("Discard & Open…") => {"Descartar y abrir…"};
    ("Discard & Return") => {"Descartar y volver"};
    ("Discard text") => {"Descartar texto"};
    ("Done") => {"Listo"};
    ("Smudge with pen pressure (M)") => {"Difuminar con la presión del lápiz (M)"};
    ("Web smudge") => {"Difuminar web"};
    ("Smudge at constant strength as in the web editor (Shift+M)") => {"Difuminar con intensidad constante como en el editor web (Mayús+M)"};
    ("Drag or enter corners") => {"Arrastra o introduce esquinas"};
    ("Draw new vector strokes (V)") => {"Dibujar nuevos trazos vectoriales (V)"};
    ("Drawing") => {"Dibujo"};
    ("File exceeds the 16 MiB limit") => {"El archivo supera el límite de 16 MiB"};
    ("Drawing limit reached. Stroke discarded.") => {"Se alcanzó el límite del dibujo. Trazo descartado."};
    ("Duplicate layer") => {"Duplicar capa"};
    ("Duration (ms)") => {"Duración (ms)"};
    ("Earlier") => {"Adelantar"};
    ("Copy ink and paint independently. All paint layers together must fit in 8 MiB.") => {"Copiar tinta y pintura de forma independiente. El límite total de pintura es de 8 MiB."};
    ("Edit frame") => {"Editar cuadro"};
    ("Edit lettering in copy…") => {"Editar rotulación en copia…"};
    ("Edit mask in copy…") => {"Editar máscara en copia…"};
    ("Edit the selected layer or its vector points") => {"Editar la capa seleccionada o sus puntos vectoriales"};
    ("Edit the source artwork. Frames sharing this drawing also change.") => {"Edita la obra original. Los cuadros que comparten este dibujo también cambiarán."};
    ("Ellipse") => {"Elipse"};
    ("Enable mask") => {"Activar máscara"};
    ("End X") => {"X final"};
    ("End Y") => {"Y final"};
    ("Enter 2 to 256 levels") => {"Introduce de 2 a 256 niveles"};
    ("Enter 20 to 600000 milliseconds") => {"Introduce de 20 a 600000 milisegundos"};
    ("Enter a pressure from 0 to 1") => {"Introduce una presión de 0 a 1"};
    ("Enter a six-digit ink color") => {"Introduce un color de tinta de seis dígitos"};
    ("Enter a six-digit ink color such as #1b273d") => {"Introduce un color de tinta de seis dígitos, como #1b273d"};
    ("Enter a threshold from 0 to 255") => {"Introduce un umbral de 0 a 255"};
    ("Enter a whole pixel lasso offset") => {"Introduce un desplazamiento del lazo en píxeles enteros"};
    ("Enter a whole pixel offset") => {"Introduce un desplazamiento en píxeles enteros"};
    ("Enter brightness from -100 to 100") => {"Introduce un brillo de -100 a 100"};
    ("Enter contrast from -100 to 100") => {"Introduce un contraste de -100 a 100"};
    ("Enter filter density from 0 to 100%") => {"Introduce una densidad de filtro de 0 a 100%"};
    ("Enter finite numbers in the selected layer fields") => {"Introduce números finitos en los campos de la capa seleccionada"};
    ("Enter highlights from -100 to 100%") => {"Introduce luces de -100 a 100%"};
    ("Enter milliseconds or 0 for the default") => {"Introduce milisegundos o 0 para el valor predeterminado"};
    ("Enter shadows from -100 to 100%") => {"Introduce sombras de -100 a 100%"};
    ("Enter the filter color as six hex digits, like #ec8a28") => {"Introduce el color del filtro con seis dígitos hex., como #ec8a28"};
    ("Enter the name of a saved preset") => {"Introduce el nombre de un preajuste guardado"};
    ("Enter the name of an existing preset") => {"Introduce el nombre de un preajuste existente"};
    ("Enter whole pixel vertex coordinates") => {"Introduce coordenadas de vértice en píxeles enteros"};
    ("Erase pixels on a paint layer or whole strokes in vector mode (E)") => {"Borrar píxeles en una capa de pintura o trazos enteros en modo vectorial (E)"};
    ("Erase whole strokes") => {"Borrar trazos completos"};
    ("Eraser") => {"Goma"};
    ("Expand") => {"Expandir"};
    ("Export") => {"Exportar"};
    ("Export APNG…") => {"Exportar APNG…"};
    ("Export GIF…") => {"Exportar GIF…"};
    ("Export PNG") => {"Exportar PNG"};
    ("Export SVG") => {"Exportar SVG"};
    ("Export all frames on white paper") => {"Exportar todos los cuadros sobre papel blanco"};
    ("Export all frames on white paper as an animated PNG") => {"Exportar todos los cuadros sobre papel blanco como PNG animado"};
    ("Export one page per frame with its captured visibility and opacity") => {"Exportar una página por cuadro con su visibilidad y opacidad capturadas"};
    ("Export…") => {"Exportar…"};
    ("Exposure +1 EV") => {"Exposición +1 EV"};
    ("Exposure −1 EV") => {"Exposición −1 EV"};
    ("Extra redo shortcut") => {"Atajo adicional para rehacer"};
    ("Extra undo shortcut") => {"Atajo adicional para deshacer"};
    ("Extra undo · Ctrl+") => {"Deshacer extra · Ctrl+"};
    ("File already exists. Choose a new filename.") => {"El archivo ya existe. Elige otro nombre."};
    ("Fill a connected region (G)") => {"Rellenar una región conectada (G)"};
    ("Fill left the pixels unchanged") => {"El relleno no modificó los píxeles"};
    ("Fill visible") => {"Relleno visible"};
    ("Filter color") => {"Color del filtro"};
    ("Filter density") => {"Densidad del filtro"};
    ("Finish the file dialog first") => {"Termina primero el diálogo de archivo"};
    ("Finish the stroke or press Escape first") => {"Termina el trazo o pulsa Escape primero"};
    ("First handle X") => {"X del primer tirador"};
    ("First handle Y") => {"Y del primer tirador"};
    ("Flip horizontal") => {"Voltear horizontal"};
    ("Flip vertical") => {"Voltear vertical"};
    ("Flood fill") => {"Relleno"};
    ("Frame duration") => {"Duración del cuadro"};
    ("Wetness (%)") => {"Humedad (%)"};
    ("Paint load (%)") => {"Carga de pintura (%)"};
    ("Mix ratio (%)") => {"Proporción de mezcla (%)"};
    ("Paint flow (%)") => {"Flujo de pintura (%)"};
    ("Brush hardness (%)") => {"Dureza del pincel (%)"};
    ("Wet mix…") => {"Mezcla…"};
    ("Mix settings…") => {"Ajustar mezcla…"};
    ("Blend the selected ink with paint on this layer (W)") => {"Mezcla la tinta seleccionada con la pintura de la capa (W)"};
    ("Wet %") => {"Humedad %"};
    ("Load %") => {"Carga %"};
    ("Mix %") => {"Mezcla %"};
    ("Flow %") => {"Flujo %"};
    ("Hardness %") => {"Dureza %"};
    ("Apply mix") => {"Aplicar mezcla"};
    ("Use 0–100% and spacing above 0 through 2") => {"Usa 0–100 % y espacio mayor que 0 y hasta 2"};
    ("Wet brush active") => {"Pincel de mezcla activo"};
    ("Play") => {"Reproducir"};
    ("Stop") => {"Detener"};
    ("Frames") => {"Cuadros"};
    ("GIF · White background") => {"GIF · Fondo blanco"};
    ("Gap") => {"Cierre"};
    ("Grow the fill this many pixels under boundary lines.") => {"Expande el relleno esta cantidad de píxeles bajo las líneas de contorno."};
    ("Grow the fill this many pixels under boundary lines. Above 0 compares visible layers on a transparent background.") => {"Expande el relleno esta cantidad de píxeles bajo las líneas de contorno. Por encima de 0 compara las capas visibles sobre un fondo transparente."};
    ("Hidden") => {"Oculta"};
    ("Hide") => {"Ocultar"};
    ("Hide Layers") => {"Ocultar capas"};
    ("Highlights %") => {"Luces %"};
    ("Highlights value") => {"Valor de luces"};
    ("History shortcuts must use uppercase letters and optional SHIFT+") => {"Los atajos del historial deben usar letras mayúsculas y SHIFT+ opcional"};
    ("History shortcuts saved") => {"Atajos del historial guardados"};
    ("Horizontal offset") => {"Desplazamiento horizontal"};
    ("Independent artwork") => {"Obra independiente"};
    ("Ink") => {"Tinta"};
    ("Ink color preview") => {"Vista previa del color de tinta"};
    ("Ink hex color") => {"Color hexadecimal de tinta"};
    ("Ink layers") => {"Capas de tinta"};
    ("Insert") => {"Insertar"};
    ("Insert after this point") => {"Insertar tras este punto"};
    ("Invalid brush settings") => {"Ajustes de pincel no válidos"};
    ("Invalid saved view") => {"Vista guardada no válida"};
    ("Invalid saved zoom or pan") => {"Zoom o desplazamiento guardado no válido"};
    ("Invalid settings file") => {"Archivo de configuración no válido"};
    ("Invert") => {"Invertir"};
    ("JPEG · White background") => {"JPEG · Fondo blanco"};
    ("Keep all lasso corners within the canvas") => {"Mantén todas las esquinas del lazo dentro del lienzo"};
    ("Keep the active artwork and remove the animation. Undo restores all frames.") => {"Conservar la obra activa y quitar la animación. Deshacer restaura todos los cuadros."};
    ("Lasso offset X") => {"Desplazamiento X del lazo"};
    ("Lasso offset Y") => {"Desplazamiento Y del lazo"};
    ("Later") => {"Atrasar"};
    ("Layer") => {"Capa"};
    ("Layer controls") => {"Controles de capa"};
    ("Layer opacity") => {"Opacidad de capa"};
    ("Layer text") => {"Texto de capa"};
    ("Layers") => {"Capas"};
    ("Lettering copy saved and verified") => {"Copia de rotulación guardada y verificada"};
    ("Levels 2–256") => {"Niveles 2–256"};
    ("Lighten") => {"Aclarar"};
    ("Line") => {"Línea"};
    ("Lock alpha") => {"Bloquear alfa"};
    ("Manage") => {"Gestionar"};
    ("Mask copy saved and verified") => {"Copia de máscara guardada y verificada"};
    ("Mask edits have no crash recovery. The source file is never changed.") => {"Las ediciones de máscara no tienen recuperación ante fallos. El archivo original nunca se modifica."};
    ("Mask matches the original") => {"La máscara coincide con el original"};
    ("Mirror the selected pixels left to right") => {"Reflejar los píxeles seleccionados de izquierda a derecha"};
    ("Mirror the selected pixels top to bottom") => {"Reflejar los píxeles seleccionados de arriba abajo"};
    ("Missing destination folder") => {"Falta la carpeta de destino"};
    ("Move") => {"Mover"};
    ("Move area") => {"Mover área"};
    ("Move down") => {"Bajar"};
    ("Move in pixels. Off-page raster pixels are cropped.") => {"Mover en píxeles. Los píxeles ráster fuera de la página se recortan."};
    ("Move lasso") => {"Mover lazo"};
    ("Move layer down (Ctrl+Down)") => {"Bajar capa (Ctrl+Abajo)"};
    ("Move layer up (Ctrl+Up)") => {"Subir capa (Ctrl+Arriba)"};
    ("Move the enclosed pixels by whole pixels") => {"Mover los píxeles encerrados en píxeles enteros"};
    ("Move up") => {"Subir"};
    ("Multiply") => {"Multiplicar"};
    ("New layer name") => {"Nombre de la nueva capa"};
    ("Next") => {"Siguiente"};
    ("Next frame") => {"Cuadro siguiente"};
    ("Next mask") => {"Máscara siguiente"};
    ("No editable text layers. Check layer locks, character styles, length or animation in the web editor.") => {"No hay capas de texto editables. Revisa los bloqueos de capa, estilos de carácter, longitud o animación en el editor web."};
    ("No editable vector masks on static boards.") => {"No hay máscaras vectoriales editables en tableros estáticos."};
    ("No layers yet") => {"Aún no hay capas"};
    ("No pixels changed") => {"No cambió ningún píxel"};
    ("No readable PNG on the clipboard") => {"No hay un PNG legible en el portapapeles"};
    ("One layer per copy. Undo changes to switch layers. Preview typography in the web editor.") => {"Una capa por copia. Deshaz los cambios para cambiar de capa. Previsualiza la tipografía en el editor web."};
    ("One vector mask per copy. Undo changes to switch layers. Preview in the web editor.") => {"Una máscara vectorial por copia. Deshaz los cambios para cambiar de capa. Previsualiza en el editor web."};
    ("Opacity") => {"Opacidad"};
    ("Open") => {"Abrir"};
    ("Open a Crossdraw drawing or PSD") => {"Abrir un dibujo de Crossdraw o PSD"};
    ("Open a lettering source first") => {"Abre primero un origen de rotulación"};
    ("Open a mask source first") => {"Primero abre un origen de máscara"};
    ("Open lettering") => {"Abrir rotulación"};
    ("Open masks") => {"Abrir máscaras"};
    ("Open requested") => {"Apertura solicitada"};
    ("Open…") => {"Abrir…"};
    ("PNG exceeds the 16 MiB clipboard limit") => {"El PNG supera el límite de 16 MiB del portapapeles"};
    ("PSD · Converts vector strokes to pixels and bakes effects") => {"PSD · Convierte los trazos vectoriales en píxeles y aplica los efectos"};
    ("Paint in the selected ink color (B)") => {"Pintar con el color de tinta seleccionado (B)"};
    ("Paint layer") => {"Capa de pintura"};
    ("Paint opacity") => {"Opacidad de pintura"};
    ("Paste") => {"Pegar"};
    ("Paste a PNG as a new paint layer (Ctrl+V)") => {"Pegar un PNG como nueva capa de pintura (Ctrl+V)"};
    ("Paste cancelled") => {"Pegado cancelado"};
    ("Pasted text was truncated. Undo and use shorter text.") => {"El texto pegado se truncó. Deshaz y usa un texto más corto."};
    ("Photo filter") => {"Filtro fotográfico"};
    ("Point X") => {"X del punto"};
    ("Point Y") => {"Y del punto"};
    ("Point pressure") => {"Presión del punto"};
    ("Points") => {"Puntos"};
    ("Polygon lasso") => {"Lazo poligonal"};
    ("Posterize") => {"Posterizar"};
    ("Posterize levels") => {"Niveles de posterización"};
    ("Preserve luminosity") => {"Conservar luminosidad"};
    ("Preserve luminosity in photo filter") => {"Conservar luminosidad en el filtro fotográfico"};
    ("Preset") => {"Preajuste"};
    ("Preset applied") => {"Preajuste aplicado"};
    ("Preset name") => {"Nombre del preajuste"};
    ("Preset removed") => {"Preajuste eliminado"};
    ("Preset saved") => {"Preajuste guardado"};
    ("Presets & shortcuts") => {"Preajustes y atajos"};
    ("Pressure") => {"Presión"};
    ("Prev") => {"Anterior"};
    ("Preview") => {"Vista previa"};
    ("Previous frame") => {"Cuadro anterior"};
    ("Previous mask") => {"Máscara anterior"};
    ("Project copy failed verification") => {"La copia del proyecto no superó la verificación"};
    ("Protect painted alpha") => {"Proteger el alfa pintado"};
    ("Reading PNG · Escape cancels") => {"Leyendo PNG · Escape cancela"};
    ("Recapture") => {"Recapturar"};
    ("Recovered unsaved work. Save a copy to keep it.") => {"Se recuperó trabajo sin guardar. Guarda una copia para conservarlo."};
    ("Recovered unsaved work. Save or discard it before opening the requested drawing.") => {"Se recuperó trabajo sin guardar. Guárdalo o descártalo antes de abrir el dibujo solicitado."};
    ("Rectangle") => {"Rectángulo"};
    ("Redo") => {"Rehacer"};
    ("Redo mask") => {"Rehacer máscara"};
    ("Redo text") => {"Rehacer texto"};
    ("Redo · Ctrl+") => {"Rehacer · Ctrl+"};
    ("Remove") => {"Quitar"};
    ("Remove old settings backups to continue") => {"Elimina las copias de seguridad de ajustes antiguas para continuar"};
    ("Remove the last vertex (Backspace)") => {"Quitar el último vértice (Retroceso)"};
    ("Rename layer") => {"Renombrar capa"};
    ("Reopened PSD did not match the exported layers") => {"El PSD reabierto no coincide con las capas exportadas"};
    ("Reopened copy did not match the drawing") => {"La copia reabierta no coincide con el dibujo"};
    ("Replace") => {"Reemplazar"};
    ("Replace this frame’s visibility and opacity from the current layers") => {"Reemplazar la visibilidad y opacidad de este cuadro con las capas actuales"};
    ("Resize about the page center") => {"Redimensionar desde el centro de la página"};
    ("Return to artwork before copying") => {"Vuelve a la obra antes de copiar"};
    ("Returned to drawing") => {"De vuelta al dibujo"};
    ("Rotate clockwise, keeping the top-left corner fixed") => {"Girar en sentido horario, manteniendo fija la esquina superior izquierda"};
    ("Rotate counterclockwise, keeping the top-left corner fixed") => {"Girar en sentido antihorario, manteniendo fija la esquina superior izquierda"};
    ("Rotate °") => {"Girar °"};
    ("Save") => {"Guardar"};
    ("No image changes to save.") => {"No hay cambios de imagen que guardar."};
    ("Save copy & close…") => {"Guardar copia y cerrar…"};
    ("Save Copy…") => {"Guardar copia…"};
    ("Save a copy or choose Discard & Return to lose this change.") => {"Guarda una copia o elige Descartar y volver para perder este cambio."};
    ("Save a copy or choose Discard text to return to your drawing.") => {"Guarda una copia o elige Descartar texto para volver a tu dibujo."};
    ("Save a mask in a new Crossdraw copy") => {"Guardar una máscara en una nueva copia de Crossdraw"};
    ("Save a new Crossdraw copy") => {"Guardar una nueva copia de Crossdraw"};
    ("Save lettering") => {"Guardar rotulación"};
    ("Save lettering in a new Crossdraw copy") => {"Guardar la rotulación en una nueva copia de Crossdraw"};
    ("Save mask") => {"Guardar máscara"};
    ("Save new") => {"Guardar nuevo"};
    ("Saved copy differs from the encoded project") => {"La copia guardada difiere del proyecto codificado"};
    ("Scale %") => {"Escala %"};
    ("Scale percent") => {"Porcentaje de escala"};
    ("Screen") => {"Trama"};
    ("Second handle X") => {"X del segundo tirador"};
    ("Second handle Y") => {"Y del segundo tirador"};
    ("Select a layer") => {"Selecciona una capa"};
    ("Select a layer first") => {"Selecciona primero una capa"};
    ("Select a paint layer") => {"Selecciona una capa de pintura"};
    ("Select a paint layer to save this tool") => {"Selecciona una capa de pintura para guardar esta herramienta"};
    ("Select a regular file") => {"Selecciona un archivo normal"};
    ("Select a visible paint layer") => {"Selecciona una capa de pintura visible"};
    ("Select a visible paint layer first") => {"Primero selecciona una capa de pintura visible"};
    ("Select a visible paint layer or press B for the brush") => {"Selecciona una capa de pintura visible o pulsa B para el pincel"};
    ("Select area") => {"Seleccionar área"};
    ("Selected area copied as PNG") => {"Área seleccionada copiada como PNG"};
    ("Set XDG_STATE_HOME or HOME to an absolute path for recovery") => {"Define XDG_STATE_HOME o HOME como ruta absoluta para la recuperación"};
    ("Set time") => {"Definir tiempo"};
    ("Shadows %") => {"Sombras %"};
    ("Shadows / highlights") => {"Sombras / luces"};
    ("Shadows value") => {"Valor de sombras"};
    ("Shapes") => {"Formas"};
    ("Shared artwork") => {"Obra compartida"};
    ("Shift") => {"Desplazar"};
    ("Show") => {"Mostrar"};
    ("Show a paint layer or create one with + Paint") => {"Muestra una capa de pintura o crea una con + Pintura"};
    ("Show or hide layers (L)") => {"Mostrar u ocultar capas (L)"};
    ("Size") => {"Grosor"};
    ("Smooth") => {"Suavizar"};
    ("Smudge") => {"Difuminar"};
    ("Smudge strength") => {"Intensidad de difuminado"};
    ("Softness") => {"Suavidad"};
    ("Start X") => {"X inicial"};
    ("Start Y") => {"Y inicial"};
    ("Strength") => {"Intensidad"};
    ("Style") => {"Estilo"};
    ("TIFF · Transparent") => {"TIFF · Transparente"};
    ("Text edits have no crash recovery. Esc moves focus to the controls.") => {"Las ediciones de texto no tienen recuperación ante fallos. Esc mueve el foco a los controles."};
    ("That letter is reserved for editing or file shortcuts") => {"Esa letra está reservada para atajos de edición o de archivo"};
    ("That name already exists. Choose Replace to update it") => {"Ese nombre ya existe. Elige Reemplazar para actualizarlo"};
    ("The clipboard, selection or lock changed. No pixels were cut.") => {"Cambió el portapapeles, la selección o el bloqueo. No se cortó nada."};
    ("The original file and your open drawing stay unchanged.") => {"El archivo original y tu dibujo abierto no cambian."};
    ("Threshold") => {"Umbral"};
    ("Threshold value") => {"Valor de umbral"};
    ("Timeline PDF") => {"PDF de cuadros"};
    ("Timeline PDF · One page per frame") => {"PDF de cuadros · Una página por cuadro"};
    ("Timeline PDF…") => {"PDF de cuadros…"};
    ("Toggle visibility (Space)") => {"Alternar visibilidad (Espacio)"};
    ("Tolerance") => {"Tolerancia"};
    ("Edit copy") => {"Editar copia"};
    ("Tools") => {"Herramientas"};
    ("Transform") => {"Transformar"};
    ("Transparent PNG") => {"PNG transparente"};
    ("Try K and Shift+K · blank removes") => {"Prueba K y Shift+K · vacío elimina"};
    ("Turn off Lock alpha before cutting") => {"Desactiva Bloquear alfa antes de cortar"};
    ("Turn the mask on or off before saving a copy") => {"Activa o desactiva la máscara antes de guardar una copia"};
    ("Undo") => {"Deshacer"};
    ("Undo mask") => {"Deshacer máscara"};
    ("Undo text") => {"Deshacer texto"};
    ("Unnamed layer") => {"Capa sin nombre"};
    ("Unsaved edits") => {"Cambios sin guardar"};
    ("Unsaved mask change") => {"Cambio de máscara sin guardar"};
    ("Usage: crossdraw-linux [drawing.crow | drawing.psd]") => {"Uso: crossdraw-linux [drawing.crow | drawing.psd]"};
    ("Use 0 for the timeline's frame rate") => {"Usa 0 para la velocidad de cuadros de la línea de tiempo"};
    ("Use Ctrl with an optional Shift and one letter") => {"Usa Ctrl con Shift opcional y una letra"};
    ("Use a letter such as K or Shift+K, or leave blank") => {"Usa una letra como K o Shift+K, o déjalo en blanco"};
    ("Use a preset name of 1 to 32 characters") => {"Usa un nombre de preajuste de 1 a 32 caracteres"};
    ("Use boundaries from all visible layers and fill only the selected paint layer") => {"Usar los límites de todas las capas visibles y rellenar solo la capa de pintura seleccionada"};
    ("Use paint layer") => {"Usar capa de pintura"};
    ("Use two different history shortcuts") => {"Usa dos atajos de historial distintos"};
    ("Use whole pixel coordinates within the canvas") => {"Usa coordenadas en píxeles enteros dentro del lienzo"};
    ("Vector ink") => {"Tinta vectorial"};
    ("Vector ink smoothing") => {"Suavizado de tinta vectorial"};
    ("Steady new vector ink strokes while drawing. 0% draws unsmoothed. Not saved.") => {"Estabiliza los nuevos trazos de tinta vectorial al dibujar. 0 % dibuja sin suavizar. No se guarda."};
    ("Verifying cut · Escape cancels") => {"Verificando corte · Escape cancela"};
    ("Vertex X") => {"X del vértice"};
    ("Vertex Y") => {"Y del vértice"};
    ("Vertical offset") => {"Desplazamiento vertical"};
    ("Vibrance +50%") => {"Intensidad +50%"};
    ("Visible artwork copied as PNG") => {"Obra visible copiada como PNG"};
    ("Wait for the clipboard or press Escape to cancel") => {"Espera al portapapeles o pulsa Escape para cancelar"};
    ("WebP · Transparent") => {"WebP · Transparente"};
    ("With Gap and Expand 0, Tolerance 0 matches on white paper. Other settings compare visible layers on a transparent background.") => {"Con Cierre y Expandir en 0, Tolerancia 0 compara sobre papel blanco. Otros valores comparan las capas visibles sobre un fondo transparente."};
    ("off") => {"desactivada"};
    ("on") => {"activada"};
    ("to X") => {"a X"};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_locale_respects_precedence_and_language_boundaries() {
        for value in ["es", "es_MX.UTF-8", "es-AR", "ES@formal", "es.UTF-8"] {
            assert!(spanish([None, Some("".into()), Some(value.into())], None));
        }
        assert!(spanish(
            [None, Some("es_ES".into()), Some("C".into())],
            None
        ));
        assert!(!spanish(
            [Some("C".into()), Some("es".into()), None],
            Some("es".into())
        ));
        assert!(!spanish([None, Some("et".into()), Some("es".into())], None));
        assert!(!spanish([None, None, Some("est".into())], None));
        assert!(!spanish([None, None, None], None));
        assert!(!spanish(
            [None, None, Some("C.UTF-8".into())],
            Some("es".into())
        ));
        assert!(spanish(
            [None, None, Some("en_US".into())],
            Some("fr:es_MX:en".into())
        ));
        assert!(!spanish(
            [None, None, Some("es".into())],
            Some("en:es".into())
        ));
    }

    #[test]
    fn spanish_brush_tip_leaves_room_for_a_stroke_in_the_smallest_window() {
        use crate::{Drawing, MIN_WINDOW, Point, test_editor, view};
        use gravitas_ui::testing::Harness;
        use std::rc::Rc;
        SPANISH.set(true);
        let mut d = Drawing::new(512, 384).unwrap();
        d.new_raster().unwrap();
        let (_dir, e) = test_editor(d);
        let mounted = e.clone();
        let mut h = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        h.frame();
        for label in ["Punta de pincel…", "Punta especial…"] {
            let area = h.find("Dibujo");
            let paper = e.paper.get();
            // The controls must leave a usable target across the middle of the canvas.
            for x in [0.47, 0.53] {
                assert!(
                    paper.contains(Point {
                        x: area.w * x,
                        y: area.h * 0.5
                    }),
                    "{area:?} {paper:?}"
                );
            }
            let b = h.find(label);
            h.click(Point {
                x: b.x + b.w / 2.,
                y: b.y + b.h / 2.,
            });
            h.frame();
            let button = h.find("Aplicar punta");
            assert!(button.y + button.h <= MIN_WINDOW.h);
            h.click(Point {
                x: button.x + button.w / 2.,
                y: button.y + button.h / 2.,
            });
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Dibujo"));
        }
        for item in ["Difuminar web", "Difuminar"] {
            let button = h.find(item);
            h.click(Point {
                x: button.x + button.w / 2.,
                y: button.y + button.h / 2.,
            });
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Dibujo"));
            assert!(e.paper.get().w > 40., "{item} {:?}", e.paper.get());
            for name in [
                "Intensidad de difuminado",
                "Suavidad del pincel",
                "Proteger el alfa pintado",
            ] {
                let r = h.find(name);
                assert!(
                    r.w > 20.
                        && r.h > 12.
                        && r.x >= 0.
                        && r.y >= 0.
                        && r.x + r.w <= MIN_WINDOW.w
                        && r.y + r.h <= MIN_WINDOW.h,
                    "{name} {r:?}"
                );
            }
        }
        e.paint.mixer.set(crossdraw_engine::MixerBrush {
            wet: 100.,
            load: 100.,
            mix: 100.,
            flow: 100.,
            ..Default::default()
        });
        h.frame();
        let mixer = h.find("Mezcla…");
        h.click(Point {
            x: mixer.x + mixer.w * 0.5,
            y: mixer.y + mixer.h * 0.5,
        });
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Humedad (%)"));
        for text in [
            "Humedad (%)",
            "Carga de pintura (%)",
            "Proporción de mezcla (%)",
            "Flujo de pintura (%)",
            "Dureza del pincel (%)",
            "Espacio en diámetros del pincel",
            "Aplicar mezcla",
            "Cancelar",
        ] {
            let r = h.find(text);
            assert!(
                r.w > 20.
                    && r.h > 12.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.x + r.w <= MIN_WINDOW.w
                    && r.y + r.h <= MIN_WINDOW.h,
                "{text} {r:?}"
            );
        }
        let apply = h.find("Aplicar mezcla");
        h.click(Point {
            x: apply.x + apply.w * 0.5,
            y: apply.y + apply.h * 0.5,
        });
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Dibujo"));
        h.find("Ajustar mezcla…");
        assert!(
            e.paper.get().w > 40.,
            "{:?} {:?} {:?}",
            e.paper.get(),
            h.find("Ajustar mezcla…"),
            h.find("Dibujo")
        );
        assert!(!e.dirty.get());
        SPANISH.set(false);
    }

    #[test]
    fn spanish_vector_smoothing_fits_beside_the_brush_controls() {
        use crate::{Drawing, MIN_WINDOW, test_editor, view};
        use gravitas_ui::testing::Harness;
        use std::rc::Rc;
        SPANISH.set(true);
        let (_dir, e) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = e.clone();
        let mut h = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        h.frame();
        for name in [
            "Suavizado de tinta vectorial",
            "Diámetro del pincel",
            "Borrar trazos completos",
            "Deshacer",
            "Rehacer",
            "Dibujo",
        ] {
            let r = h.find(name);
            assert!(
                r.w > 0.
                    && r.h > 0.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.x + r.w <= MIN_WINDOW.w
                    && r.y + r.h <= MIN_WINDOW.h,
                "{name} {r:?}"
            );
        }
        assert!(e.paper.get().w > 40., "{:?}", e.paper.get());
        SPANISH.set(false);
    }

    #[test]
    fn spanish_controls_fit_and_frame_edits_keep_their_shortcuts() {
        use crate::{Drawing, MIN_WINDOW, Point, test_editor, view};
        use gravitas_ui::{
            event::{Key, Modifiers},
            testing::Harness,
        };
        use std::rc::Rc;

        SPANISH.set(true);
        let (_dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let mut ui = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        ui.frame();
        let button = |ui: &Harness, name: &str| {
            let r = ui.find(name);
            assert!(
                r.x >= 0.
                    && r.y >= 0.
                    && r.w > 0.
                    && r.h > 0.
                    && r.x + r.w <= ui.size().w
                    && r.y + r.h <= ui.size().h,
                "{name} {r:?}"
            );
            Point {
                x: r.x + r.w / 2.,
                y: r.y + r.h / 2.,
            }
        };
        assert_eq!(ui.focused_name().as_deref(), Some("Dibujo"));
        for name in [
            "Guardar copia…",
            "Deshacer",
            "Rehacer",
            "Herramientas",
            "Editar copia",
            "Color hexadecimal de tinta",
        ] {
            button(&ui, name);
        }
        ui.click(button(&ui, "Cuadros"));
        ui.frame();
        for name in [
            "Duración del cuadro",
            "Cuadros  0",
            "Gestionar",
            "Exportar APNG…",
        ] {
            button(&ui, name);
        }
        editor.frame_duration.set("12".into());
        ui.frame();
        ui.click(button(&ui, "Capturar"));
        ui.frame();
        assert_eq!(
            editor.message.peek(),
            "Elige una duración de cuadro de 20 a 600000 ms"
        );
        assert_eq!(editor.drawing.borrow().frame_count(), 0);
        editor.frame_duration.set("170".into());
        ui.frame();
        ui.click(button(&ui, "Capturar"));
        ui.frame();
        assert!(editor.frame_status().contains("Cuadro 1 de 1"));
        assert_eq!(
            editor.drawing.borrow().animation().unwrap().duration(0),
            Some(170.)
        );
        ui.key(
            Key::Char('z'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        ui.frame();
        assert_eq!(editor.drawing.borrow().frame_count(), 0);
        ui.key(
            Key::Char('y'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        ui.frame();
        assert_eq!(
            editor.drawing.borrow().animation().unwrap().duration(0),
            Some(170.)
        );
        SPANISH.set(false);
    }

    #[test]
    fn scaled_command_menus_fit_the_window_and_return_keyboard_focus() {
        use crate::{Drawing, MIN_WINDOW, test_editor, view};
        use gravitas_ui::{
            event::{Key, Modifiers, NamedKey},
            testing::Harness,
        };
        use std::rc::Rc;
        for spanish in [false, true] {
            SPANISH.set(spanish);
            let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
            let mut ui = Harness::new(MIN_WINDOW, 2., move || {
                view(e, Rc::new(|_| panic!("unexpected chooser")), || {
                    panic!("unexpected close")
                })
            });
            let frame = ui.frame();
            let size = (frame.width(), frame.height());
            for title in [
                if spanish { "Herramientas" } else { "Tools" },
                if spanish { "Editar copia" } else { "Edit copy" },
            ] {
                let r = ui.find(title);
                assert!(
                    r.w > 30.
                        && r.h > 20.
                        && r.x >= 0.
                        && r.y >= 0.
                        && r.x + r.w <= MIN_WINDOW.w
                        && r.y + r.h <= MIN_WINDOW.h,
                    "{title} {r:?}"
                );
                for _ in 0..32 {
                    if ui.focused_name().as_deref() == Some(title) {
                        break;
                    }
                    ui.key(Key::Named(NamedKey::Tab), Modifiers::default());
                    ui.frame();
                }
                assert_eq!(ui.focused_name().as_deref(), Some(title));
                ui.key(Key::Named(NamedKey::Enter), Modifiers::default());
                ui.frame();
                assert_eq!(ui.popup_count(), 1);
                let frame = ui.popup_frame(0);
                let popup = (frame.width(), frame.height());
                assert!(
                    popup.0 <= size.0 && popup.1 <= size.1,
                    "{title} popup {popup:?} exceeds {size:?}"
                );
                ui.key(Key::Named(NamedKey::Escape), Modifiers::default());
                ui.frame();
                assert_eq!(ui.popup_count(), 0);
                assert_eq!(ui.focused_name().as_deref(), Some(title));
            }
        }
        SPANISH.set(false);
    }

    #[test]
    fn spanish_curve_and_blend_keyboard_traversal_survives_minimum_size_and_popup_dismissal() {
        use crate::{Drawing, MIN_WINDOW, test_editor, view};
        use gravitas_ui::{
            event::{Key, Modifiers, NamedKey},
            testing::Harness,
        };
        use std::rc::Rc;
        SPANISH.set(true);
        let (dir, editor) = test_editor(Drawing::new(32, 32).unwrap());
        let fixture = dir.path().join("curve.crow");
        std::fs::write(&fixture, include_bytes!("../../fixtures/curves.crow")).unwrap();
        editor.start_curve(&fixture).unwrap();
        let mounted = editor.clone();
        let mut h = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        h.frame();
        let key = |h: &mut Harness, n| {
            h.key(Key::Named(n), Modifiers::default());
            h.frame();
        };
        let fit = |h: &Harness, n: &str| {
            let r = h.find(n);
            assert!(
                r.w >= 28.
                    && r.h >= 22.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.x + r.w <= h.size().w
                    && r.y + r.h <= h.size().h,
                "{n} {r:?}"
            );
        };
        let focus = |h: &Harness, n: &str| assert_eq!(h.focused_name().as_deref(), Some(n));
        focus(&h, "Curva cúbica");
        for label in ["Siguiente", "Ajustar", "Ajuste · No"] {
            key(&mut h, NamedKey::Tab);
            focus(&h, label)
        }
        key(&mut h, NamedKey::Enter);
        assert_eq!(h.popup_count(), 1);
        key(&mut h, NamedKey::Escape);
        assert_eq!(h.popup_count(), 0);
        focus(&h, "Ajuste · No");
        key(&mut h, NamedKey::Enter);
        for _ in 0..5 {
            key(&mut h, NamedKey::Down)
        }
        key(&mut h, NamedKey::Enter);
        focus(&h, "Curva cúbica");
        for name in [
            "Siguiente",
            "Control 1",
            "Control 2",
            "Ancla final",
            "Curva X",
            "Curva Y",
            "Aplicar",
            "Guardar copia y cerrar…",
            "Volver al dibujo",
            "Dividir copia…",
            "Ajuste · Bordes y centro",
        ] {
            fit(&h, name)
        }
        assert!(
            h.find("Curva cúbica").h >= 88.,
            "{:?}",
            h.find("Curva cúbica")
        );
        key(&mut h, NamedKey::Right);
        key(&mut h, NamedKey::Escape);
        fit(&h, "Descartar y volver");
        let r = h.find("Descartar y volver");
        h.click(crate::Point {
            x: r.x + 3.,
            y: r.y + r.h / 2.,
        });
        h.frame();
        focus(&h, "Dibujo");
        std::fs::write(&fixture, include_bytes!("../../fixtures/masks.crow")).unwrap();
        editor.start_layers(&fixture).unwrap();
        h.frame();
        focus(&h, "Ocultar capa");
        for name in [
            "Capa siguiente",
            "Normal",
            "Número de capa",
            "Opacidad de capa (%)",
            "Aplicar opacidad",
            "A la izquierda",
            "A la derecha",
            "Hacia arriba",
            "Hacia abajo",
            "Copia con viñeta…",
            "Volver al dibujo",
        ] {
            fit(&h, name)
        }
        let r = h.find("Normal");
        h.click(crate::Point {
            x: r.x + 3.,
            y: r.y + r.h / 2.,
        });
        h.frame();
        assert_eq!(h.popup_count(), 1);
        key(&mut h, NamedKey::Escape);
        assert_eq!(h.popup_count(), 0);
        assert!(editor.layer_copy.peek().is_some());
        key(&mut h, NamedKey::Escape);
        focus(&h, "Dibujo");
        std::fs::write(&fixture, include_bytes!("../../fixtures/linked.crow")).unwrap();
        editor.start_smart(&fixture, true).unwrap();
        h.frame();
        focus(&h, "Actualizar PNG…");
        for n in [
            "Actualizar PNG…",
            "Guardar copia y cerrar…",
            "Volver al dibujo",
            "Vista previa del PNG almacenado",
        ] {
            fit(&h, n)
        }
        key(&mut h, NamedKey::Escape);
        focus(&h, "Dibujo");
        SPANISH.set(false);
    }
}
