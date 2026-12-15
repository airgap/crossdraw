// Exact keys keep translations separate from document text and file paths.
pub(super) const ENTRIES: &[(&str, &str)] = &[
    // Menu bar
    ("&File", "&Archivo"),
    ("&Edit", "&Edición"),
    ("&Tools", "&Herramientas"),
    ("&Layers", "&Capas"),
    ("T&ransform", "&Transformar"),
    ("Ad&justments", "A&justes"),
    ("&Animation", "A&nimación"),
    ("&Presets", "&Preajustes"),
    ("&Shapes", "&Formas"),
    ("&View", "&Ver"),
    // File
    ("&Open…\tCtrl+O", "&Abrir…\tCtrl+O"),
    ("&Save Copy…\tCtrl+S", "&Guardar copia…\tCtrl+S"),
    (
        "Place PNG as &new layer…\tCtrl+Shift+O",
        "Co&locar PNG como capa nueva…\tCtrl+Shift+O",
    ),
    ("&Edit lettering in copy…", "&Editar texto en una copia…"),
    (
        "Edit vector mas&k in copy…",
        "Editar &máscara vectorial en una copia…",
    ),
    (
        "Export &PNG (white)…\tCtrl+Shift+P",
        "Exportar &PNG (fondo blanco)…\tCtrl+Shift+P",
    ),
    ("Export transparent PN&G…", "Exportar PNG t&ransparente…"),
    ("Export &JPEG (white)…", "Exportar &JPEG (fondo blanco)…"),
    ("Export G&IF (white)…", "Exportar G&IF (fondo blanco)…"),
    ("Export &animated GIF…", "Exportar GIF a&nimado…"),
    ("Export animate&d PNG (APNG)…", "Exportar PNG anima&do (APNG)…"),
    ("Export &WebP…", "Exportar &WebP…"),
    ("Export &TIFF…", "Exportar &TIFF…"),
    ("Export S&VG…\tCtrl+Shift+V", "Exportar S&VG…\tCtrl+Shift+V"),
    ("Export PD&F…", "Exportar PD&F…"),
    (
        "Export ti&meline PDF (one page per frame)…",
        "E&xportar PDF de línea de tiempo (una página por fotograma)…",
    ),
    ("Export &layered PSD…", "Exportar PSD por &capas…"),
    ("E&xit\tAlt+F4", "&Salir\tAlt+F4"),
    ("Replace embedded PNG so&urces in copy…","Sustituir PNG incrustad&os en una copia…"),
    ("Choose a drawing with embedded PNG sources","Elige un dibujo con imágenes PNG incrustadas"),
    ("Choose a matching PNG source","Elige un PNG del mismo tamaño"),
    ("&Refresh linked PNGs in copy…","Actualizar PNG del arc&hivo vinculado en una copia…"),
    ("Choose a drawing with linked PNG sources","Elige un dibujo con imágenes PNG vinculadas"),
    ("Linked PNG sources","Imágenes PNG vinculadas"),
    ("No editable linked PNGs on unlocked static sRGB boards.","No hay imágenes PNG vinculadas editables en mesas estáticas sRGB desbloqueadas."),
    ("Choose a PNG with the listed name and size. Ctrl+Z and Ctrl+Y follow changes across all links. Save Copy keeps the link and its refreshed pixels.","Elige un PNG con el nombre y el tamaño indicados. Ctrl+Z y Ctrl+Y recorren todos los enlaces. Guardar copia conserva el enlace y los píxeles actualizados."),
    (" · Cached source already matches."," · La imagen guardada ya coincide."),
    ("Choose a file no larger than 16 MiB.","Elige un archivo de 16 MiB como máximo."),
    ("Select the named PNG source {0}. Capitalization must match.","Elige el archivo PNG {0}. Respeta las mayúsculas y minúsculas."),
    ("The linked filename exceeds 255 UTF-16 units.","El nombre del archivo vinculado supera las 255 unidades UTF-16."),
    ("Refreshed image failed readback","Error al verificar la imagen actualizada"),
    ("Choose a new .crow file for the linked PNG copy.","Elige un archivo .crow nuevo para la copia del PNG vinculado."),
    ("Embedded PNG sources","Imágenes PNG incrustadas"),
    ("&Images by board and layer","&Imágenes por mesa y capa"),
    ("Source before filters and transforms","Original sin filtros ni transformaciones"),
    ("Choose an 8-bit sRGB PNG of the same size. Ctrl+Z and Ctrl+Y apply to the selected image. Save Copy keeps all replacements.",
    "Elige un PNG sRGB de 8 bits del mismo tamaño. Ctrl+Z y Ctrl+Y se aplican a la imagen seleccionada. Guardar copia conserva todos los cambios."),
    ("Choose &PNG…","Elegir &PNG…"),
    ("No editable PNG sources. Choose an uncompressed sRGB .crow v3 drawing with unlocked, embedded PNG images on a static board.",
    "No hay imágenes PNG editables. Elige un dibujo .crow v3 sRGB sin comprimir con imágenes PNG incrustadas y desbloqueadas en una mesa estática."),
    ("{0} × {1} px · Undo {2} · Redo {3}","{0} × {1} px · Deshacer {2} · Rehacer {3}"),
    (" · Same pixels. No change."," · Píxeles idénticos. Sin cambios."),
    ("Source preview unavailable.","Vista previa de la imagen no disponible."),
    ("Discard all PNG replacements in this copy?","¿Descartar todos los cambios de imágenes PNG de esta copia?"),
    ("Choose a new .crow file for the embedded PNG copy.","Elige un archivo .crow nuevo para la copia con imágenes PNG incrustadas."),
    ("Use a PNG up to 16 MiB","Usa un PNG de hasta 16 MiB"),
    ("Not a PNG file","El archivo no es PNG"),
    ("Use a static, 8-bit sRGB PNG without a profile or orientation metadata","Usa un PNG sRGB estático de 8 bits sin perfil ni metadatos de orientación"),
    ("Expected a complete uncompressed .crow v3 file up to 16 MiB","Se necesita un archivo .crow v3 completo sin comprimir de hasta 16 MiB"),
    ("Edit cubic &handles in copy…", "Editar tiradores de c&urva en una copia…"),
    ("Choose a drawing to edit cubic handles", "Elige un dibujo para editar tiradores de curva"),
    ("Choose a new .crow file for the curve copy.", "Elige un archivo .crow nuevo para la copia de la curva."),
    ("No editable cubic segments. Choose an uncompressed .crow v3 drawing with unlocked curves on a static board.",
    "No hay segmentos cúbicos editables. Elige un dibujo .crow v3 sin comprimir con curvas desbloqueadas en una mesa estática."),
    ("Handle editor unavailable.","El editor de tiradores no está disponible."),
    ("Windows could not measure this dialog for the display.","Windows no pudo medir este cuadro de diálogo para la pantalla."),
    ("Windows could not fit all controls on this display.","Windows no pudo ajustar todos los controles a esta pantalla."),
    ("This editor needs more screen space. Reduce display scaling or move Crossdraw to a larger screen.","Este editor necesita más espacio. Reduce la escala de la pantalla o mueve Crossdraw a una pantalla más grande."),
    ("Type two numbers, x then y, separated by a space.","Escribe dos números, x e y, separados por un espacio."),
    ("Control 1","Control 1"),
    ("Control 2","Control 2"),
    ("Anchor","Ancla"),
    ("Control &1 · x {0}, y {1}","Control &1 · x {0}, y {1}"),
    ("Control &2 · x {0}, y {1}","Control &2 · x {0}, y {1}"),
    ("&Anchor · x {0}, y {1}","&Ancla · x {0}, y {1}"),
    ("Segment {2} · {0} · Path {1}","Segmento {2} · {0} · Trazado {1}"),
    ("Edit cubic handles","Editar tiradores de curva"),
    ("&Cubic segments by board, bottom to top:","Segmentos &cúbicos por mesa, de abajo arriba:"),
    ("Windows could not list every cubic segment.","Windows no pudo mostrar todos los segmentos cúbicos."),
    ("Choose a cubic segment.","Elige un segmento cúbico."),
    ("Snaps within 6 screen pixels on drag or 4 document units when typing.","Ajuste de 6 píxeles al arrastrar y 4 unidades del documento al escribir."),
    ("Save &split copy…","Guardar copia di&vidida…"),
    ("Saved a midpoint split in a new file. The current segment remains editable.","Se guardó la división por la mitad en otro archivo. Puedes seguir editando el segmento."),
    ("Cannot split a curve with extra segment data","No se puede dividir una curva con datos adicionales de segmento"),
    ("Splitting this styled or transformed curve could change its appearance","Dividir esta curva con estilo o transformación podría cambiar su aspecto"),
    ("Curve in layer coordinates","Curva en coordenadas de capa"),
    ("Drag 1, 2 or A. Esc or releasing outside cancels. Select a button to type coordinates.","Arrastra 1, 2 o A. Esc o soltar fuera cancela. Elige un botón para escribir coordenadas."),
    ("Arrows move the focused point by 1. Ctrl+Z undoes, Ctrl+Y redoes.","Las flechas mueven el punto activo 1 unidad. Ctrl+Z deshace, Ctrl+Y rehace."),
    ("Start unavailable. Use the point buttons.","Inicio no disponible. Usa los botones de los puntos."),
    ("{0} · Layer x {1}, y {2}","{0} · Capa x {1}, y {2}"),
    ("The curve needs a start anchor","La curva necesita un ancla inicial"),
    ("The curve needs a preceding anchor","La curva necesita un ancla anterior"),
    ("Snapping needs a positive finite zoom and threshold, and a grid size of at least 1","El ajuste necesita un zoom y un umbral positivos finitos y una cuadrícula de al menos 1"),
    ("Snap &typed coordinates too","Ajustar también al &escribir"),
    ("Snap to &guides","Ajustar a &guías"),
    ("Snap to art&board","Ajustar a la &mesa"),
    ("Snap to 8 px gri&d","Ajustar a la c&uadrícula de 8 px"),
    ("Snap to whole &pixels","Ajustar a &píxeles enteros"),
    ("Edit cubic handles — {0}","Editar tiradores de curva — {0}"),
    ("Windows could not initialize the handle editor shortcuts.","Windows no pudo activar los atajos del editor de tiradores."),
    ("Type x then y in layer coordinates, separated by a space. Now x {0}, y {1}.","Escribe x e y en coordenadas de la capa, separadas por un espacio. Ahora x {0}, y {1}."),
    ("as typed","sin ajuste"),
    ("The point was already there.","El punto ya estaba ahí."),
    ("Moved exactly as typed.","Se usaron las coordenadas exactas."),
    ("Snapped to document x {0}, y {1}.","Ajuste en el documento a x {0}, y {1}."),
    ("Discard the changes to these handles?","¿Descartar los cambios de estos tiradores?"),
    ("Coordinates must be finite numbers within ±65536","Las coordenadas deben ser números finitos entre -65536 y 65536"),
    ("Snapping supports translated layers in untransformed groups only","El ajuste solo admite capas trasladadas en grupos sin transformar"),
    ("Artboard guides must hold horizontal and vertical lists of numbers","Las guías de la mesa requieren listas numéricas horizontales y verticales"),
    ("Snapping needs the artboard's numeric x, y, width and height","El ajuste requiere valores numéricos de x, y, ancho y alto de la mesa"),
    ("Workspace settings exceed 1 KiB.", "Los ajustes del espacio superan 1 KiB."),
    ("Workspace settings are disabled. Repair or move {0} and restart. {1}", "Los ajustes del espacio están desactivados. Repara o mueve {0} y reinicia. {1}"),
    ("Edit layer visibility, opacity, &blend and position in copy…","Editar visi&bilidad, opacidad, fusión y posición en una copia…"),
    ("Choose a drawing to edit layer visibility, opacity, blend and position","Elige un dibujo para editar la visibilidad, opacidad, fusión y posición de las capas"),
    ("Save &panel copy…","Guardar copia con &panel…"),
    ("Save panel copy adds a comic panel to the selected layer’s board in a new file. It includes all current edits and keeps this history open.","Guardar copia con panel añade un panel de cómic a la mesa de la capa seleccionada. Incluye todos los cambios y conserva el historial abierto."),
    ("Panel copy saved. Use File → Edit lettering in copy and choose the new file to add text. Further layer edits here affect the original draft.","Copia con panel guardada. Ve a Archivo → Editar texto en una copia y elige el nuevo archivo. Los cambios posteriores afectan al borrador original."),
    ("Choose a new .crow file for the comic panel copy.","Elige un nuevo archivo .crow para la copia con panel."),
    ("A comic panel needs a static artboard with valid dimensions and layers","El panel requiere una mesa estática con dimensiones y capas válidas"),
    ("The panel would exceed the project size limit","El panel superaría el límite de tamaño del proyecto"),
    ("Choose an editable layer on the destination artboard","Elige una capa editable en la mesa de destino"),
    ("Missing pattern raster","Falta la imagen del patrón"),
    ("Invalid document resolution","Resolución de documento no válida"),
    ("Panel changed on reopening","El panel cambió al volver a abrirlo"),
    ("Layer visibility, opacity, blend and position","Visibilidad, opacidad, fusión y posición de capas"),
    ("Layer editor unavailable.","El editor de capas no está disponible."),
    ("Windows could not list every editable layer.","Windows no pudo mostrar todas las capas editables."),
    ("No editable layers. Choose an uncompressed .crow v3 drawing with unlocked layers on a static board.","No hay capas editables. Elige un dibujo .crow v3 sin comprimir con capas desbloqueadas en una mesa de trabajo estática."),
    ("&Layers by board, bottom to top. Indented layers are inside groups.","&Lista por mesa, de abajo arriba. Las sangrías indican capas dentro de grupos."),
    ("&Visible","&Visible"),
    ("&Opacity {0}%…","&Opacidad {0}%…"),
    ("&Blend · {0}…","&Fusión · {0}…"),
    ("&Move in parent · x {0}, y {1}…","&Mover en el contenedor · x {0}, y {1}…"),
    ("Auto-layout · x {0}, y {1}","Diseño automático · x {0}, y {1}"),
    ("Layer position unavailable","Posición no disponible"),
    ("Enter two whole offsets in parent units, separated by a space. Positive moves right and down. Negative moves left and up.","Escribe dos desplazamientos enteros en unidades del contenedor, separados por un espacio. Positivos para derecha y abajo, negativos para izquierda y arriba."),
    ("Move layer within parent","Mover capa en el contenedor"),
    ("Layer has no numeric transform x and y within ±65536","La capa no tiene coordenadas x e y entre −65536 y 65536"),
    ("Moves must be finite and keep the layer within ±65536","El movimiento debe ser finito y mantener la capa entre −65536 y 65536"),
    ("Auto-layout positions this layer in the web editor","El diseño automático coloca esta capa en el editor web"),
    ("Move would exceed the project size limit","El movimiento superaría el límite de tamaño del proyecto"),
    ("Blend unavailable","Fusión no disponible"),
    ("Blend mode edit would exceed the project size limit","El cambio de fusión superaría el límite de tamaño del proyecto"),
    ("Layer has no blend mode that both the web and native editors support","La capa no tiene un modo de fusión compatible con ambos editores"),
    ("Opacity unavailable","Opacidad no disponible"),
    ("Layer opacity","Opacidad de capa"),
    ("Enter an opacity from 0 to 100 percent.","Escribe una opacidad entre el 0 y el 100 por ciento."),
    ("Hidden groups hide children. Ctrl+Z undoes, Ctrl+Y redoes. Move by 1 parent unit per arrow press or 10 with Shift.","Un grupo oculto oculta sus capas. Ctrl+Z deshace y Ctrl+Y rehace. Cada flecha mueve 1 unidad del contenedor o 10 con Mayús."),
    ("Discard the layer changes in this copy?","¿Descartar los cambios de capas en esta copia?"),
    ("Choose a new .crow file for the layer copy.","Elige un archivo .crow nuevo para la copia de las capas."),
    ("Choose a new .crow file for the drawing copy.", "Elige un archivo .crow nuevo para la copia del dibujo."),
    ("Choose a new .crow file for the lettering copy.", "Elige un archivo .crow nuevo para la copia del texto."),
    ("Choose a new .crow file for the mask copy.", "Elige un archivo .crow nuevo para la copia de la máscara."),
    ("Choose a new file name for the copy.", "Elige un nombre de archivo nuevo para la copia."),
    ("Choose a new file name without a colon.", "Elige un nombre de archivo nuevo sin dos puntos."),
    // File dialogs
    ("Export PNG", "Exportar PNG"),
    ("Export transparent PNG", "Exportar PNG transparente"),
    ("Export JPEG", "Exportar JPEG"),
    ("Export GIF", "Exportar GIF"),
    ("Export animated GIF", "Exportar GIF animado"),
    ("Export animated PNG", "Exportar PNG animado"),
    ("Export WebP", "Exportar WebP"),
    ("Export TIFF", "Exportar TIFF"),
    ("Export SVG", "Exportar SVG"),
    ("Export PDF", "Exportar PDF"),
    ("Export timeline PDF", "Exportar PDF de línea de tiempo"),
    ("Export PSD", "Exportar PSD"),
    ("PNG image (*.png)", "Imagen PNG (*.png)"),
    ("Crossdraw drawings (*.crow)", "Dibujos de Crossdraw (*.crow)"),
    ("Drawings (*.crow, *.psd)", "Dibujos (*.crow, *.psd)"),
    ("Export rectangle as PNG", "Exportar rectángulo como PNG"),
    ("Place PNG as layer", "Colocar PNG como capa"),
    (
        "Choose a drawing to edit lettering",
        "Elige un dibujo para editar su texto",
    ),
    (
        "Choose a drawing to switch a vector mask",
        "Elige un dibujo para activar o desactivar una máscara vectorial",
    ),
    ("Open drawing", "Abrir dibujo"),
    ("Save a new copy", "Guardar una copia nueva"),
    (
        "File dialog failed ({0})",
        "Error en el cuadro de diálogo de archivos ({0})",
    ),
    (
        "Color dialog failed ({0})",
        "Error en el cuadro de diálogo de color ({0})",
    ),
    // Unsaved work
    (
        "Crossdraw recovered unsaved work. Save a copy before opening the requested file? Choose No to discard recovered work, or Cancel to keep it open.",
        "Crossdraw recuperó trabajo sin guardar. ¿Quieres guardar una copia antes de abrir el archivo solicitado? Si respondes que no, se descartará el trabajo recuperado. Pulsa Esc para mantenerlo abierto.",
    ),
    (
        "Save the current drawing before opening another file? Choose No to discard unsaved work, or Cancel to keep this drawing open.",
        "¿Quieres guardar el dibujo actual antes de abrir otro archivo? Si respondes que no, se perderán los cambios. Pulsa Esc para mantener abierto este dibujo.",
    ),
    (
        "Save a copy before leaving this drawing? Choose No to discard unsaved work.",
        "¿Quieres guardar una copia antes de salir de este dibujo? Si respondes que no, se perderán los cambios.",
    ),
    // Edit
    ("&Undo\tCtrl+Z", "&Deshacer\tCtrl+Z"),
    ("&Redo\tCtrl+Y", "&Rehacer\tCtrl+Y"),
    ("&Paste PNG as layer\tCtrl+V", "&Pegar PNG como capa\tCtrl+V"),
    ("Polygon &lasso\tL", "&Lazo poligonal\tL"),
    ("&Copy lasso\tCtrl+C", "&Copiar lazo\tCtrl+C"),
    ("Cu&t lasso\tCtrl+X", "Cor&tar lazo\tCtrl+X"),
    ("&Move lasso…", "&Mover lazo…"),
    (
        "Remove last lasso p&oint\tBackspace",
        "&Quitar el último punto del lazo\tBackspace",
    ),
    ("&Deselect lasso\tEsc", "De&seleccionar lazo\tEsc"),
    (
        "Horizontal and vertical offsets in canvas pixels, such as 10, -5. The moved pixels must stay on the canvas.",
        "Desplazamiento horizontal y vertical en píxeles del lienzo, por ejemplo 10, -5. Los píxeles movidos deben quedar dentro del lienzo.",
    ),
    ("Move lasso", "Mover lazo"),
    // Tools
    ("&Wet mixer brush…", "Pincel &mezclador…"),
    ("Wet mixer brush", "Pincel mezclador"),
    ("Mixer #{0} · {1} px", "Mezclador #{0} · {1} px"),
    ("Wet {0}% · load {1}% · mix {2}% · flow {3}%{4}", "Humedad {0}% · carga {1}% · mezcla {2}% · flujo {3}%{4}"),
    ("&Wet (%) · 0 to 100", "&Humedad (%) · 0 a 100"),
    ("&Load (%) · 0 to 100", "&Carga (%) · 0 a 100"),
    ("&Mix (%) · 0 to 100", "&Mezcla (%) · 0 a 100"),
    ("&Flow (%) · 0 to 100", "&Flujo (%) · 0 a 100"),
    ("&Hardness · 0 to 1", "&Dureza · 0 a 1"),
    ("Text&ured paint…", "Pint&ura con textura…"),
    ("Textured paint", "Pintura con textura"),
    ("&Texture", "&Textura"),
    ("&Pressure response", "Respuesta a la &presión"),
    ("&Spacing × diameter (above 0 to 2)", "&Espaciado × diámetro (más de 0 a 2)"),
    ("S&moothing (%) · 0 to 90", "&Suavizado (%) · 0 a 90"),
    ("Ti&lt boost (%) · 0 to 100", "Aumento por &inclinación (%) · 0 a 100"),
    ("Texture sc&ale (%) · 10 to 1000", "Esc&ala de textura (%) · 10 a 1000"),
    ("Texture &depth (%) · 0 to 100", "Profundi&dad de textura (%) · 0 a 100"),
    ("Brush settings unavailable.", "No se pudo configurar el pincel."),
    ("Enter a number in the indicated range.", "Escribe un número dentro del intervalo indicado."),
    ("Brush spacing, smoothing, tilt or texture out of range", "Espaciado, suavizado, inclinación o textura fuera de rango"),
    ("Canvas", "Lienzo"),
    ("Burlap", "Arpillera"),
    ("Noise", "Ruido"),
    ("Brick", "Ladrillo"),
    ("Crosshatch", "Rayado cruzado"),
    ("Smooth", "Suave"),
    ("Linear", "Lineal"),
    ("Light pressure", "Presión ligera"),
    ("Heavy pressure", "Presión fuerte"),
    ("{0} · Paint #{1} · {2}", "{0} · Pintura #{1} · {2}"),
    ("&Brush\tB", "&Pincel\tB"),
    ("Stroke &Eraser\tE", "&Borrador de trazos\tE"),
    ("Ink &color…\tC", "&Color de tinta…\tC"),
    ("&Smaller brush\t[", "Pincel más &fino\t["),
    ("&Larger brush\t]", "Pincel más &grueso\t]"),
    (
        "Live &ink smoothing (vector brush)",
        "&Suavizado de tinta en vivo (pincel vectorial)",
    ),
    ("&25% · light", "&25% · ligero"),
    ("&50% · medium", "&50% · medio"),
    ("&75% · strong", "&75% · fuerte"),
    ("&90% · strongest", "&90% · máximo"),
    ("&Paint pixels\tP", "Pi&ntar píxeles\tP"),
    ("Erase pi&xels\tX", "Borrar pí&xeles\tX"),
    ("S&mudge pixels\tM", "&Difuminar píxeles\tM"),
    ("Web smudge (&no pressure)\tShift+M", "Difuminado &web (sin presión)\tShift+M"),
    ("&Fill selected layer\tF", "&Rellenar la capa seleccionada\tF"),
    (
        "Fill using &visible layers\tShift+F",
        "Rellenar con las capas &visibles\tShift+F",
    ),
    ("Lock &alpha\tA", "Bloquear &alfa\tA"),
    ("Increase softness by 10%", "Aumentar la suavidad un 10%"),
    ("Decrease softness by 10%", "Reducir la suavidad un 10%"),
    (
        "Decrease paint opacity or smudge strength by 10%",
        "Reducir un 10% la opacidad de pintura o la intensidad del difuminado",
    ),
    (
        "Increase paint opacity or smudge strength by 10%",
        "Aumentar un 10% la opacidad de pintura o la intensidad del difuminado",
    ),
    ("Fill &tolerance", "&Tolerancia de relleno"),
    ("&0 · exact colors", "&0 · colores exactos"),
    ("&24 · similar colors", "&24 · colores similares"),
    ("&64 · broad range", "&64 · rango amplio"),
    ("Close fill &gaps", "Cerrar &huecos del relleno"),
    ("&0 · off", "&0 · desactivado"),
    ("&1 px", "&1 px"),
    ("&2 px", "&2 px"),
    ("&3 px", "&3 px"),
    ("Expan&d fill", "&Expandir relleno"),
    (
        "Select a visible raster layer or add one with Ctrl+N.",
        "Selecciona una capa ráster visible o añade una con Ctrl+N.",
    ),
    // Layers
    ("No ink layers", "Sin capas de tinta"),
    ("&Select layer", "&Seleccionar capa"),
    ("Layers {0}–{1}", "Capas {0}–{1}"),
    ("&New raster layer\tCtrl+N", "&Nueva capa ráster\tCtrl+N"),
    ("Decrease opacity by 10%", "Reducir la opacidad un 10%"),
    ("Increase opacity by 10%", "Aumentar la opacidad un 10%"),
    ("Blend &mode", "&Modo de fusión"),
    // Blend modes arrive as their `Debug` names.
    ("Normal", "Normal"),
    ("Multiply", "Multiplicar"),
    ("Screen", "Trama"),
    ("Darken", "Oscurecer"),
    ("Lighten", "Aclarar"),
    ("&Rename layer…", "&Renombrar capa…"),
    ("Du&plicate layer", "&Duplicar capa"),
    ("Move rectan&gle…", "Mover rectán&gulo…"),
    ("&Clear rectangle…", "&Limpiar rectángulo…"),
    ("E&xport rectangle as PNG…", "E&xportar rectángulo como PNG…"),
    (
        "&Transform or copy rectangle",
        "&Transformar o copiar rectángulo",
    ),
    ("Flip &horizontally", "Voltear &horizontalmente"),
    ("Flip &vertically", "Voltear &verticalmente"),
    ("Rotate 90° &clockwise", "Girar 90° a la &derecha"),
    ("Rotate 90° countercloc&kwise", "Girar 90° a la &izquierda"),
    ("Copy to &new layer", "Copiar a una capa &nueva"),
    (
        "Select layer &above\tPage Up",
        "Seleccionar la capa de &arriba\tPage Up",
    ),
    (
        "Select layer &below\tPage Down",
        "Seleccionar la capa de a&bajo\tPage Down",
    ),
    ("&Visible\tCtrl+H", "&Visible\tCtrl+H"),
    ("Move &up\tCtrl+Page Up", "S&ubir\tCtrl+Page Up"),
    ("Move &down\tCtrl+Page Down", "Ba&jar\tCtrl+Page Down"),
    ("D&elete layer\tDelete", "&Eliminar capa\tDelete"),
    (
        "Keep top left. Swap width and height.",
        "Se mantiene la esquina superior izquierda y se intercambian el ancho y el alto.",
    ),
    ("Keep the same position.", "Se mantiene la misma posición."),
    (
        "Measure from the top left.",
        "Mide desde la esquina superior izquierda.",
    ),
    (
        "x, y, width, height in pixels ({0} × {1}). {2}",
        "x, y, ancho, alto en píxeles ({0} × {1}). {2}",
    ),
    ("Select a layer.", "Selecciona una capa."),
    ("Rename layer", "Renombrar capa"),
    ("Enter a layer name.", "Escribe un nombre para la capa."),
    ("Move rectangle", "Mover rectángulo"),
    ("Clear rectangle", "Limpiar rectángulo"),
    ("Export rectangle", "Exportar rectángulo"),
    (
        "x, y, width, height, horizontal offset, vertical offset",
        "x, y, ancho, alto, desplazamiento horizontal, desplazamiento vertical",
    ),
    (
        "x, y, width, height to clear to transparent",
        "x, y, ancho, alto del área que quedará transparente",
    ),
    (
        "x, y, width, height before opacity and blending",
        "x, y, ancho, alto antes de aplicar opacidad y fusión",
    ),
    (
        "Layer pixels on a {0} × {1} canvas from top left (0, 0). Enter {2}.",
        "Píxeles de la capa en un lienzo de {0} × {1} desde la esquina superior izquierda (0, 0). Escribe {2}.",
    ),
    // Transform
    (
        "Around canvas center · raster edges crop",
        "Alrededor del centro del lienzo · se recortan los bordes ráster",
    ),
    ("Move left 1 px\tLeft", "Mover 1 px a la izquierda\tLeft"),
    ("Move right 1 px\tRight", "Mover 1 px a la derecha\tRight"),
    ("Move up 1 px\tUp", "Mover 1 px hacia arriba\tUp"),
    ("Move down 1 px\tDown", "Mover 1 px hacia abajo\tDown"),
    ("Rotate 15° counterclockwise", "Girar 15° a la izquierda"),
    ("&Rotate 15° clockwise", "&Girar 15° a la derecha"),
    ("Shrink to 90%", "Reducir al 90%"),
    ("&Enlarge to 110%", "&Ampliar al 110%"),
    ("Apply &brush to ink path", "Aplicar &pincel al trazado de tinta"),
    ("Edit ink &points\tF2", "&Editar puntos de tinta\tF2"),
    ("Drag a point · Esc cancels a drag · F2 exits", "Arrastra un punto · Esc cancela el arrastre · F2 sale"),
    ("Previous point\tCtrl+Left", "Punto anterior\tCtrl+Left"),
    ("Next point\tCtrl+Right", "Punto siguiente\tCtrl+Right"),
    (
        "Insert midpoint after selection\tInsert",
        "Insertar punto medio tras la selección\tInsert",
    ),
    (
        "Delete selected point\tCtrl+Delete",
        "Eliminar el punto seleccionado\tCtrl+Delete",
    ),
    ("Decrease pressure by 5%", "Reducir la presión un 5%"),
    ("Increase pressure by 5%", "Aumentar la presión un 5%"),
    // Adjustments
    ("&Invert\tCtrl+I", "&Invertir\tCtrl+I"),
    ("&Desaturate", "&Desaturar"),
    ("Threshold 64", "Umbral 64"),
    ("&Threshold 128", "&Umbral 128"),
    ("Threshold 192", "Umbral 192"),
    ("Posterize 2 levels", "Posterizar 2 niveles"),
    ("&Posterize 4 levels", "&Posterizar 4 niveles"),
    ("Posterize 8 levels", "Posterizar 8 niveles"),
    ("&Brightness +10", "&Brillo +10"),
    ("Brightness −10", "Brillo −10"),
    ("&Contrast +10", "&Contraste +10"),
    ("Contrast −10", "Contraste −10"),
    ("&Vibrance +50%", "In&tensidad +50%"),
    ("&Exposure +1 EV", "&Exposición +1 EV"),
    ("Exposure −1 EV", "Exposición −1 EV"),
    ("Photo &filter #ec8a00 25%", "&Filtro de fotografía #ec8a00 25%"),
    (
        "&Shadows +25, highlights +25",
        "&Sombras +25, iluminaciones +25",
    ),
    ("Black and &white…", "Blanco y &negro…"),
    ("Black and white", "Blanco y negro"),
    (
        "Red, yellow, green, cyan, blue and magenta, each from -200 to 300, separated by spaces.",
        "Rojo, amarillo, verde, cian, azul y magenta, cada uno de -200 a 300, separados por espacios.",
    ),
    (
        "Enter six numbers from -200 to 300 for red, yellow, green, cyan, blue and magenta.",
        "Escribe seis números de -200 a 300 para rojo, amarillo, verde, cian, azul y magenta.",
    ),
    (
        "&Remove all adjustments from layer",
        "&Quitar todos los ajustes de la capa",
    ),
    // Animation
    (
        "Capture shares artwork. Playback uses saved visibility and opacity.",
        "La captura comparte el dibujo. La reproducción usa la visibilidad y la opacidad guardadas.",
    ),
    ("&Capture 100 ms\tCtrl+K", "&Capturar 100 ms\tCtrl+K"),
    ("Capture &250 ms", "Capturar &250 ms"),
    ("Capture &500 ms", "Capturar &500 ms"),
    ("Capture &1 second", "Capturar &1 segundo"),
    (
        "Make &independent copy\tF8",
        "Crear copia &independiente\tF8",
    ),
    ("Pre&vious frame\tF6", "Fotograma &anterior\tF6"),
    ("&Next frame\tF7", "Fotograma &siguiente\tF7"),
    ("Edit &frame by number…", "Editar fotograma por &número…"),
    ("Frame &duration…", "&Duración del fotograma…"),
    (
        "&Update frame visibility and opacity from layers",
        "Act&ualizar visibilidad y opacidad del fotograma desde las capas",
    ),
    ("Move frame &earlier", "Mover fotograma an&tes"),
    ("Move frame &later", "Mover fotograma des&pués"),
    ("Dele&te current frame…", "&Eliminar fotograma actual…"),
    ("&Play / stop\tSpace", "&Reproducir / detener\tSpace"),
    ("&Remove all frames…", "&Quitar todos los fotogramas…"),
    (
        "Frame 1 to {0}. Edits affect every frame that shares this drawing.",
        "Fotograma del 1 al {0}. Los cambios afectan a todos los fotogramas que comparten este dibujo.",
    ),
    ("Edit frame", "Editar fotograma"),
    (
        "Enter a frame number from 1 to {0}.",
        "Escribe un número de fotograma del 1 al {0}.",
    ),
    (
        "Milliseconds (0 uses frame rate). GIF needs 20 ms or more. APNG uses whole ms.",
        "Milisegundos (0 usa la velocidad de fotogramas). GIF necesita 20 ms o más. APNG usa ms enteros.",
    ),
    ("Frame duration", "Duración del fotograma"),
    (
        "Enter milliseconds between 0 and 600000.",
        "Escribe un valor entre 0 y 600000 milisegundos.",
    ),
    (
        "Delete this frame? A drawing used only by this frame will also be removed.",
        "¿Eliminar este fotograma? También se quitará el dibujo que solo usa este fotograma.",
    ),
    ("Delete frame", "Eliminar fotograma"),
    (
        "Remove all frames? Only the current drawing will remain.",
        "¿Quitar todos los fotogramas? Solo se conservará el dibujo actual.",
    ),
    ("Remove all frames", "Quitar todos los fotogramas"),
    ("No animation", "No hay animación"),
    // Shapes
    (
        "Editable outlines in the current brush color and size",
        "Contornos editables con el color y el tamaño actuales del pincel",
    ),
    ("&Line…", "&Línea…"),
    ("&Rectangle…", "&Rectángulo…"),
    ("&Ellipse…", "&Elipse…"),
    ("Cubic &Bézier…", "&Bézier cúbica…"),
    ("Add line", "Añadir línea"),
    ("Add rectangle", "Añadir rectángulo"),
    ("Add ellipse", "Añadir elipse"),
    ("Add cubic Bézier", "Añadir Bézier cúbica"),
    ("Start x, y, end x, y", "Inicio x, y, fin x, y"),
    (
        "Opposite corners, x1, y1, x2, y2",
        "Esquinas opuestas, x1, y1, x2, y2",
    ),
    (
        "Center x, y, horizontal radius, vertical radius",
        "Centro x, y, radio horizontal, radio vertical",
    ),
    (
        "Start x, y, control 1 x, y, control 2 x, y, end x, y",
        "Inicio x, y, control 1 x, y, control 2 x, y, fin x, y",
    ),
    (
        "{0}. Use commas and canvas pixels ({1} × {2}).",
        "{0}. Usa comas y píxeles del lienzo ({1} × {2}).",
    ),
    // View
    ("Zoom &in\tCtrl++", "&Acercar\tCtrl++"),
    ("Zoom &out\tCtrl+-", "Ale&jar\tCtrl+-"),
    ("&Fit page\tCtrl+0", "Ajustar a la &página\tCtrl+0"),
    ("Pan &left\tShift+Left", "Desplazar a la i&zquierda\tShift+Left"),
    ("Pan &right\tShift+Right", "Desplazar a la &derecha\tShift+Right"),
    ("Pan &up\tShift+Up", "Desplazar hacia a&rriba\tShift+Up"),
    ("Pan &down\tShift+Down", "Desplazar hacia a&bajo\tShift+Down"),
    (
        "Ctrl+wheel zooms · Middle-drag pans · Pinch or pan with two fingers",
        "Ctrl+rueda para zoom · Arrastra con el botón central o usa dos dedos",
    ),
    // Window title status
    (" (recovered)", " (recuperado)"),
    (" · alpha locked", " · alfa bloqueado"),
    (
        "{0} px · opacity {1}% · softness {2}%{3}",
        "{0} px · opacidad {1}% · suavidad {2}%{3}",
    ),
    ("Brush {0} px · #{1}", "Pincel {0} px · #{1}"),
    (" · smoothing {0}%", " · suavizado {0}%"),
    ("Stroke Eraser", "Borrador de trazos"),
    ("Paint #{0} · {1}", "Pintura #{0} · {1}"),
    ("Pixel Eraser · {0}", "Borrador de píxeles · {0}"),
    (
        "Smudge {0} px · strength {1}% · softness {2}%{3}",
        "Difuminado {0} px · intensidad {1}% · suavidad {2}%{3}",
    ),
    (
        "Web smudge {0} px · strength {1}% · softness {2}%{3}",
        "Difuminado web {0} px · intensidad {1}% · suavidad {2}%{3}",
    ),
    ("Fill visible (white paper)", "Relleno visible (papel blanco)"),
    (
        "Fill visible (transparent board)",
        "Relleno visible (mesa de trabajo transparente)",
    ),
    (" (exact)", " (exacta)"),
    (
        "{0} #{1} · opacity {2}% · tolerance {3}{4} · gap {5} px · expand {6} px{7}",
        "{0} #{1} · opacidad {2}% · tolerancia {3}{4} · huecos {5} px · expansión {6} px{7}",
    ),
    (
        "Polygon lasso · {0} point · {1} · Esc to dismiss{2}",
        "Lazo poligonal · {0} punto · {1} · Esc para descartar{2}",
    ),
    (
        "Polygon lasso · {0} points · {1} · Esc to dismiss{2}",
        "Lazo poligonal · {0} puntos · {1} · Esc para descartar{2}",
    ),
    ("Click to add corners", "Haz clic para añadir vértices"),
    (
        "Ctrl+C / Ctrl+X / Edit → Move",
        "Ctrl+C / Ctrl+X / Edición → Mover lazo",
    ),
    (
        " · Point {0}/{1} ({2}, {3}) · {4}%",
        " · Punto {0}/{1} ({2}, {3}) · {4}%",
    ),
    (
        "Playback {0}/{1} · Space to stop",
        "Reproduciendo {0}/{1} · Space para detener",
    ),
    ("{0}% of fit · {1}", "{0}% del tamaño ajustado · {1}"),
    // Pointer and display failures raised by the shell itself
    (
        "Could not capture the mouse for panning.",
        "No se pudo capturar el ratón para desplazar la vista.",
    ),
    (
        "Could not capture mouse input.",
        "No se pudo capturar la entrada del ratón.",
    ),
    ("Could not display the drawing.", "No se pudo mostrar el dibujo."),
    ("Incomplete pen history", "Historial del lápiz incompleto"),
    // Lettering and mask workflows
    (
        "No editable text layers. Choose an uncompressed .crow v3 drawing with unlocked text.",
        "No hay capas de texto editables. Elige un dibujo .crow v3 sin comprimir con texto desbloqueado.",
    ),
    (
        "No switchable vector masks. Choose an uncompressed .crow v3 drawing with an unlocked vector mask on a static board.",
        "No hay máscaras vectoriales que se puedan activar o desactivar. Elige un dibujo .crow v3 sin comprimir con una máscara vectorial desbloqueada en una mesa de trabajo estática.",
    ),
    ("Edit lettering", "Editar texto"),
    (
        "&Text layers by board, bottom to top:",
        "Capas de &texto por mesa de trabajo, de abajo hacia arriba:",
    ),
    (
        "Windows could not list every text layer.",
        "Windows no pudo mostrar todas las capas de texto.",
    ),
    ("Choose a text layer.", "Elige una capa de texto."),
    (
        "&Text (Ctrl+Z undo, Ctrl+Y redo):",
        "&Texto (Ctrl+Z deshace, Ctrl+Y rehace):",
    ),
    ("&Undo", "&Deshacer"),
    ("&Redo", "&Rehacer"),
    ("Save &Copy…", "Guardar &copia…"),
    ("&Edit…", "&Editar…"),
    (
        "{0}. Board {1} · Layer {2}",
        "{0}. Mesa de trabajo {1} · Capa {2}",
    ),
    ("Unnamed", "Sin nombre"),
    ("{0} · Text “{1}”", "{0} · Texto «{1}»"),
    ("Edit lettering — {0}", "Editar texto — {0}"),
    (
        "The text reached the editor limit, so the last input was cut short. Lettering is limited to 64 KiB.",
        "El texto alcanzó el límite del editor y la última entrada quedó recortada. El texto está limitado a 64 KiB.",
    ),
    (
        "Windows would alter characters in this lettering. Use the web editor.",
        "Windows alteraría caracteres de este texto. Usa el editor web.",
    ),
    (
        "The text editor returned more text than it can hold.",
        "El editor de texto devolvió más texto del que puede contener.",
    ),
    (
        "The Windows text editor could not switch to plain text.",
        "El editor de texto de Windows no pudo cambiar a texto sin formato.",
    ),
    (
        "The Windows text editor refused the 64 KiB lettering limit.",
        "El editor de texto de Windows rechazó el límite de 64 KiB para el texto.",
    ),
    (
        "Discard the changes to this text?",
        "¿Descartar los cambios de este texto?",
    ),
    ("{0} · Mask on", "{0} · Máscara activada"),
    ("{0} · Mask off", "{0} · Máscara desactivada"),
    ("Edit mask", "Editar máscara"),
    (
        "&Layers with vector masks by board, bottom to top:",
        "&Capas con máscara vectorial por mesa de trabajo, de abajo hacia arriba:",
    ),
    (
        "Windows could not list every masked layer.",
        "Windows no pudo mostrar todas las capas con máscara.",
    ),
    ("Choose a masked layer.", "Elige una capa con máscara."),
    ("Vector &mask enabled", "&Máscara vectorial activada"),
    (
        "Ctrl+Z to undo, Ctrl+Y to redo",
        "Ctrl+Z para deshacer, Ctrl+Y para rehacer",
    ),
    ("Edit mask — {0}", "Editar máscara — {0}"),
    (
        "Windows could not initialize the mask editor shortcuts.",
        "Windows no pudo preparar los atajos del editor de máscaras.",
    ),
    (
        "Mask editor unavailable.",
        "El editor de máscaras no está disponible.",
    ),
    (
        "Discard the change to this mask?",
        "¿Descartar el cambio de esta máscara?",
    ),
    // Prompt dialog
    ("OK", "Aceptar"),
    ("Cancel", "Cancelar"),
    (
        "This value is too long to edit without truncation.",
        "Este valor es demasiado largo para editarlo sin recortarlo.",
    ),
    // Presets
    ("Brush and shortcut settings", "Ajustes de pincel y atajos"),
    (
        "Presets and custom shortcuts are disabled. Repair or move {0} and restart. {1}",
        "Los preajustes y los atajos personalizados están desactivados. Repara o mueve {0} y reinicia Crossdraw. {1}",
    ),
    ("Settings unavailable", "Ajustes no disponibles"),
    (
        "&Save current tool as preset…\tCtrl+Shift+B",
        "&Guardar la herramienta actual como preajuste…\tCtrl+Shift+B",
    ),
    ("Smudge · {0} px", "Difuminado · {0} px"),
    ("Web smudge · {0} px", "Difuminado web · {0} px"),
    ("Fill visible · #{0}", "Relleno visible · #{0}"),
    ("Fill · #{0}", "Relleno · #{0}"),
    (
        "Opacity {0}% · tolerance {1} · gap {2} px · expand {3} px{4}",
        "Opacidad {0}% · tolerancia {1} · huecos {2} px · expansión {3} px{4}",
    ),
    ("StrokeEraser", "Borrador de trazos"),
    ("PixelEraser", "Borrador de píxeles"),
    (
        "Strength {0}% · softness {1}%{2}",
        "Intensidad {0}% · suavidad {1}%{2}",
    ),
    (
        "Opacity {0}% · softness {1}%{2}",
        "Opacidad {0}% · suavidad {1}%{2}",
    ),
    ("&Apply", "&Aplicar"),
    ("&Rename…", "&Renombrar…"),
    (
        "&Update from current tool…",
        "Ac&tualizar con la herramienta actual…",
    ),
    ("&Delete…", "&Eliminar…"),
    (
        "Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z always work",
        "Ctrl+Z, Ctrl+Y y Ctrl+Shift+Z siempre funcionan",
    ),
    ("&Undo shortcut…", "Atajo para &deshacer…"),
    ("&Redo shortcut…", "Atajo para &rehacer…"),
    (
        "Restore &default shortcuts",
        "Restaurar los atajos &predeterminados",
    ),
    (
        "Delete a preset before adding more than {0}.",
        "Elimina un preajuste antes de añadir más de {0}.",
    ),
    ("Save brush preset", "Guardar preajuste de pincel"),
    (
        "Name this tool and its current color, size and paint settings.",
        "Pon nombre a esta herramienta con su color, tamaño y ajustes de pintura actuales.",
    ),
    ("Undo shortcut", "Atajo para deshacer"),
    ("Redo shortcut", "Atajo para rehacer"),
    (
        "Type Ctrl+letter or Ctrl+Shift+letter. Leave blank to remove this shortcut.",
        "Escribe Ctrl+letra o Ctrl+Shift+letra. Déjalo en blanco para quitar este atajo.",
    ),
    ("Rename brush preset", "Renombrar preajuste de pincel"),
    (
        "Choose a new preset name.",
        "Elige un nombre nuevo para el preajuste.",
    ),
    (
        "Replace “{0}” with your current tool settings?",
        "¿Reemplazar «{0}» con los ajustes actuales de la herramienta?",
    ),
    ("Delete “{0}”?", "¿Eliminar «{0}»?"),
    ("Brush preset", "Preajuste de pincel"),
    // Tool panel, workspace and language captions integrated outside this file
    ("Clipboard has no PNG. Copy a PNG or use File > Place PNG.", "El portapapeles no contiene un PNG. Copia un PNG o usa Archivo > Colocar PNG."),
    ("Clipboard PNG must be at most 16 MiB.", "El PNG del portapapeles no debe superar los 16 MiB."),
    ("PNG must be at most 16 MiB to copy.", "El PNG que copies no debe superar los 16 MiB."),
    ("Only PNG data can be copied as PNG.", "Solo se pueden copiar datos PNG como PNG."),
    ("Copying needs an owner window.", "Se necesita una ventana activa para copiar."),
    ("Enter a visible preset name of at most 48 characters.", "Escribe un nombre visible de hasta 48 caracteres."),
    ("Invalid saved brush color, size, opacity or softness.", "El color, tamaño, opacidad o suavidad del pincel guardado no es válido."),
    ("Select a visible raster layer or add one with Ctrl+N before applying this preset.", "Antes de aplicar este preajuste, selecciona una capa ráster visible o añade una con Ctrl+N."),
    ("Type Ctrl+letter or Ctrl+Shift+letter.", "Escribe Ctrl+letra o Ctrl+Shift+letra."),
    ("Choose a single letter after Ctrl+ or Ctrl+Shift+.", "Elige una sola letra después de Ctrl+ o Ctrl+Shift+."),
    ("Shortcut unavailable. Try Ctrl+J or Ctrl+Shift+J.", "Ese atajo no está disponible. Prueba con Ctrl+J o Ctrl+Shift+J."),
    ("Choose a unique preset name.", "Elige un nombre de preajuste que no esté en uso."),
    ("Choose different keys for undo and redo.", "Elige teclas distintas para deshacer y rehacer."),
    ("Brush and shortcut settings exceed 32 KiB.", "Los ajustes de pinceles y atajos superan los 32 KiB."),
    ("Add horizontal and vertical offsets as signed integers.", "Escribe los desplazamientos horizontal y vertical como enteros con signo."),
    ("Capture a frame before copying it.", "Captura un fotograma antes de copiarlo."),
    ("Enter the requested number of coordinates.", "Escribe la cantidad de coordenadas solicitada."),
    ("Enter x, y, width and height as nonnegative integers.", "Escribe x, y, ancho y alto como enteros no negativos."),
    ("Finish the current stroke first.", "Termina el trazo actual primero."),
    ("Open one .crow or .psd drawing at a time.", "Abre un solo dibujo .crow o .psd a la vez."),
    ("Preview limit reached. The stroke was discarded. Undo or erase ink to free space, or try a shorter stroke.", "Se alcanzó el límite de la vista previa y se descartó el trazo. Deshaz o borra trazos para liberar espacio o prueba un trazo más corto."),
    ("Select a layer to rename.", "Selecciona la capa que quieras renombrar."),
    ("Select a visible paint layer.", "Selecciona una capa de pintura visible."),
    ("Select an existing frame.", "Selecciona un fotograma existente."),
    ("Too many coordinates.", "Hay demasiadas coordenadas."),
    ("Saved view exceeds 2 KiB.", "La vista guardada supera los 2 KiB."),
    ("Saved view is outside the zoom or pan limits.", "La vista guardada supera los límites de zoom o desplazamiento."),
    ("Alpha lock keeps the layer's transparency. Unlock alpha (A) to cut.", "El bloqueo alfa conserva la transparencia de la capa. Desbloquea el alfa (A) para cortar."),
    ("Click at least three lasso points on the visible paint layer.", "Haz clic en al menos tres puntos del lazo sobre la capa de pintura visible."),
    ("Enter horizontal and vertical offsets as signed integers, such as 10, -5.", "Escribe desplazamientos horizontal y vertical como enteros con signo, por ejemplo 10, -5."),
    ("The drawing or lasso changed while copying. Nothing was cut.", "El dibujo o el lazo cambió durante la copia. No se cortó nada."),
    ("Frame", "Fotograma"),
    ("Shared by", "Compartido por"),
    ("frames", "fotogramas"),
    ("Independent cel", "Dibujo independiente"),
    ("Copying this cel would exceed the 8 MiB pixel budget","La copia de este dibujo superaría el límite de 8 MiB para píxeles"),
    ("Raster layers exceed the 8 MiB pixel budget","Las capas de píxeles superan el límite de 8 MiB para píxeles"),
    ("Base drawing", "Dibujo base"),
    ("Export layered PSD", "Exportar PSD por capas"),
    ("PSD exports pixel layers with adjustments applied. Animation frames and editable vector paths are omitted. Save a .crow copy to retain them. Continue?", "El PSD incluye capas de píxeles con los ajustes aplicados. Se omiten los fotogramas y los trazados vectoriales editables. Guarda una copia .crow para conservarlos. ¿Quieres continuar?"),
    ("Layer", "Capa"),
    ("of", "de"),
    ("Raster", "Ráster"),
    ("Visible", "Visible"),
    ("Hidden", "Oculta"),
    ("Effects", "Efectos"),
    ("Undo", "Deshacer"),
    ("Redo", "Rehacer"),
    ("Brush", "Pincel"),
    ("Stroke eraser", "Borrador de trazos"),
    ("Color", "Color"),
    ("Smaller", "Más fino"),
    ("Larger", "Más grueso"),
    ("New raster", "Nueva capa ráster"),
    ("Paint", "Pintura"),
    ("Pixel eraser", "Borrador de píxeles"),
    ("Fill", "Relleno"),
    ("Smudge", "Difuminado"),
    ("Tool &panel", "Panel de &herramientas"),
    ("&Hidden", "&Oculto"),
    ("&Right", "&Derecha"),
    ("&Bottom", "&Inferior"),
    ("&Thumb rail", "Barra para el &pulgar"),
    ("Workspace &color", "&Color del área de trabajo"),
    ("&System", "&Sistema"),
    ("&Light", "&Claro"),
    ("&Dark", "&Oscuro"),
    ("Lan&guage", "&Idioma"),
    // Language names stay in their own language so either can be found.
    ("&English", "&English"),
    ("E&spañol", "E&spañol"),
    (
        "Reopen Crossdraw to use the new language.",
        "Vuelve a abrir Crossdraw para usar el nuevo idioma.",
    ),
];

/// Spanish for an exact English UI string. Anything else is returned as is,
/// because callers also pass names and messages that are not ours to translate.
pub(super) fn translate(text: &str) -> &str {
    ENTRIES
        .iter()
        .find(|&&(english, _)| english == text)
        .map_or(text, |&(_, spanish)| spanish)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{translate, ENTRIES};

    fn mnemonics(label: &str) -> Vec<char> {
        let mut found = Vec::new();
        let mut chars = label.chars();
        while let Some(c) = chars.next() {
            if c == '&' {
                match chars.next() {
                    // `&&` is a literal ampersand, not a mnemonic.
                    Some('&') | None => {}
                    Some(key) => found.extend(key.to_lowercase()),
                }
            }
        }
        found
    }

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = (0..text.len().saturating_sub(2))
            .filter_map(|i| text.get(i..i + 3))
            .filter(|s| {
                let b = s.as_bytes();
                b[0] == b'{' && b[1].is_ascii_digit() && b[2] == b'}'
            })
            .collect();
        found.sort_unstable();
        found
    }

    // Key names inside prose and file patterns that must reach the user verbatim.
    fn fixed_tokens(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | ':' | '/'))
            .map(|t| t.trim_end_matches('.'))
            .filter(|t| {
                let chord = ["Ctrl+", "Shift+", "Alt+"].iter().any(|m| t.starts_with(m))
                    && t.rsplit('+').next().is_some_and(|key| {
                        key.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit())
                    });
                let pattern = t.starts_with("*.")
                    || (t.starts_with('.') && t[1..].starts_with(|c: char| c.is_ascii_lowercase()));
                chord || pattern
            })
            .collect();
        found.sort_unstable();
        found
    }

    // Each popup and dialog has its own mnemonic namespace.
    fn groups() -> Vec<Vec<&'static str>> {
        let mut groups = vec![
            vec![
                "&File",
                "&Edit",
                "&Tools",
                "&Layers",
                "T&ransform",
                "Ad&justments",
                "&Animation",
                "&Presets",
                "&Shapes",
                "&View",
            ],
            [
                "&Open…\tCtrl+O",
                "&Save Copy…\tCtrl+S",
                "Place PNG as &new layer…\tCtrl+Shift+O",
                "&Edit lettering in copy…",
                "Edit vector mas&k in copy…",
                "Edit cubic &handles in copy…",
                "Edit layer visibility, opacity, &blend and position in copy…",
                "Replace embedded PNG so&urces in copy…",
                "&Refresh linked PNGs in copy…",
            ]
            .into_iter()
            .chain(EXPORTS.map(|e| e.2))
            .chain(["E&xit\tAlt+F4"])
            .collect(),
            [
                "&Undo\tCtrl+Z",
                "&Redo\tCtrl+Y",
                "&Paste PNG as layer\tCtrl+V",
            ]
            .into_iter()
            .chain(LASSO_COMMANDS.map(|c| c.1))
            .collect(),
            [
                "&Brush\tB",
                "Stroke &Eraser\tE",
                "Ink &color…\tC",
                "&Smaller brush\t[",
                "&Larger brush\t]",
            ]
            .into_iter()
            .chain(PAINT_TOOLS.map(|t| t.1))
            .chain([SMOOTHING_MENU, TOLERANCE_MENU, GAP_MENU, EXPAND_MENU])
            .collect(),
            [
                "No ink layers",
                "&Select layer",
                "&New raster layer\tCtrl+N",
                "Decrease opacity by 10%",
                "Increase opacity by 10%",
                "Blend &mode",
                "&Rename layer…",
                "Du&plicate layer",
                "Move rectan&gle…",
                "&Clear rectangle…",
                "E&xport rectangle as PNG…",
                "&Transform or copy rectangle",
            ]
            .into_iter()
            .chain(LAYER_COMMANDS.map(|c| c.2))
            .collect(),
            REGION_ACTIONS.map(|a| a.1).to_vec(),
            ["Around canvas center · raster edges crop"]
                .into_iter()
                .chain(TRANSFORMS.map(|t| t.2))
                .collect(),
            EFFECTS
                .map(|e| e.2)
                .into_iter()
                .chain([BLACK_WHITE_LABEL, "&Remove all adjustments from layer"])
                .collect(),
            vec!["Black and white", BLACK_WHITE_HINT, "OK", "Cancel"],
            ["Capture shares artwork. Playback uses saved visibility and opacity."]
                .into_iter()
                .chain(CAPTURES.map(|c| c.2))
                .chain([
                    "Make &independent copy\tF8",
                    "Pre&vious frame\tF6",
                    "&Next frame\tF7",
                    "Edit &frame by number…",
                    "Frame &duration…",
                    "&Update frame visibility and opacity from layers",
                    "Move frame &earlier",
                    "Move frame &later",
                    "Dele&te current frame…",
                    "&Play / stop\tSpace",
                    "&Remove all frames…",
                ])
                .collect(),
            vec![
                "Brush and shortcut settings",
                "Settings unavailable",
                "&Save current tool as preset…\tCtrl+Shift+B",
                "Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z always work",
                "&Undo shortcut…",
                "&Redo shortcut…",
                "Restore &default shortcuts",
            ],
            vec![
                "&Apply",
                "&Rename…",
                "&Update from current tool…",
                "&Delete…",
            ],
            ["Editable outlines in the current brush color and size"]
                .into_iter()
                .chain(SHAPES.map(|s| s.2))
                .collect(),
            VIEW_COMMANDS
                .map(|v| v.1)
                .into_iter()
                .chain([
                    "Ctrl+wheel zooms · Middle-drag pans · Pinch or pan with two fingers",
                    "Tool &panel",
                    "Workspace &color",
                    "Lan&guage",
                ])
                .collect(),
            vec!["&Hidden", "&Right", "&Bottom", "&Thumb rail"],
            vec!["&System", "&Light", "&Dark"],
            vec!["&English", "E&spañol"],
            vec!["Export layered PSD", "PSD exports pixel layers with adjustments applied. Animation frames and editable vector paths are omitted. Save a .crow copy to retain them. Continue?"],
            vec!["OK", "Cancel"],
            brush::LABELS.to_vec(),
            wet::LABELS.to_vec(),
            vec!["&Text layers by board, bottom to top:", "&Edit…", "Cancel"],
            vec![
                "&Text (Ctrl+Z undo, Ctrl+Y redo):",
                "&Undo",
                "&Redo",
                "Save &Copy…",
                "Cancel",
            ],
            vec![
                "&Layers with vector masks by board, bottom to top:",
                "&Edit…",
                "Cancel",
            ],
            vec![
                "Vector &mask enabled",
                "Ctrl+Z to undo, Ctrl+Y to redo",
                "&Undo",
                "&Redo",
                "Save &Copy…",
                "Cancel",
            ],
            vec!["&Layers by board, bottom to top. Indented layers are inside groups.","&Visible","&Opacity {0}%…","&Blend · {0}…","&Move in parent · x {0}, y {1}…","Hidden groups hide children. Ctrl+Z undoes, Ctrl+Y redoes. Move by 1 parent unit per arrow press or 10 with Shift.","&Undo","&Redo","Save &panel copy…","Save &Copy…","Cancel"],
            vec!["Embedded PNG sources", "&Images by board and layer", "Source before filters and transforms", "Choose &PNG…","&Undo","&Redo","Save &Copy…","Cancel"],
            vec!["&Cubic segments by board, bottom to top:", "&Edit…", "Cancel"],
            vec!["Control &1 · x {0}, y {1}", "Control &2 · x {0}, y {1}", "&Anchor · x {0}, y {1}", "Snaps within 6 screen pixels on drag or 4 document units when typing.", "Snap to &guides", "Snap to art&board", "Snap to 8 px gri&d", "Snap to whole &pixels", "Snap &typed coordinates too", "&Undo", "&Redo", "Save &split copy…", "Save &Copy…", "Cancel"],
        ];
        groups.extend([TOLERANCES, GAPS, EXPANSIONS].map(|c| c.map(|t| t.2).to_vec()));
        groups.push(SMOOTHINGS.map(|t| t.2).to_vec());
        groups
    }

    fn listed(text: &str) -> bool {
        ENTRIES.iter().any(|&(english, _)| english == text)
    }

    #[test]
    fn table_lists_each_english_string_once() {
        let mut keys: Vec<&str> = ENTRIES.iter().map(|e| e.0).collect();
        keys.sort_unstable();
        let count = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), count);
    }

    #[test]
    fn every_menu_and_dialog_label_has_spanish() {
        let missing: Vec<&str> = groups()
            .into_iter()
            .flatten()
            .chain(EXPORTS.map(|e| e.4))
            .chain(SHAPES.into_iter().flat_map(|s| [s.3, s.4]))
            .filter(|label| !listed(label))
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
        // Blend modes are listed by the names `layers_menu` formats with `Debug`.
        for (_, mode) in BLENDS {
            let name = format!("{mode:?}");
            assert!(listed(&name), "{name}");
        }
    }

    #[test]
    fn integration_captions_are_listed() {
        for caption in [
            "Undo",
            "Redo",
            "Brush",
            "Stroke eraser",
            "Color",
            "Smaller",
            "Larger",
            "New raster",
            "Paint",
            "Pixel eraser",
            "Fill",
            "Smudge",
            "Tool &panel",
            "&Hidden",
            "&Right",
            "&Bottom",
            "&Thumb rail",
            "Workspace &color",
            "&System",
            "&Light",
            "&Dark",
            "Lan&guage",
            "&English",
            "E&spañol",
            "Reopen Crossdraw to use the new language.",
        ] {
            assert!(listed(caption), "{caption}");
        }
        assert_eq!(translate("Lan&guage"), "&Idioma");
        assert_eq!(translate("E&spañol"), "E&spañol");
    }

    #[test]
    fn spanish_keeps_chords_mnemonics_placeholders_and_file_patterns() {
        for &(english, spanish) in ENTRIES {
            assert!(!spanish.is_empty() && !spanish.contains('\0'), "{english}");
            assert_eq!(
                english.split_once('\t').map(|s| s.1),
                spanish.split_once('\t').map(|s| s.1),
                "{english}"
            );
            assert_eq!(
                mnemonics(english).len(),
                mnemonics(spanish).len(),
                "{english} → {spanish}"
            );
            assert!(mnemonics(spanish).len() <= 1, "{spanish}");
            assert_eq!(placeholders(english), placeholders(spanish), "{english}");
            assert_eq!(fixed_tokens(english), fixed_tokens(spanish), "{english}");
        }
    }

    #[test]
    fn mnemonics_stay_unique_in_each_menu_and_dialog() {
        fn english(text: &str) -> &str {
            text
        }
        for group in groups() {
            for language in [english as fn(&str) -> &str, translate] {
                let mut keys: Vec<char> = group
                    .iter()
                    .flat_map(|label| mnemonics(language(label)))
                    .collect();
                let count = keys.len();
                keys.sort_unstable();
                keys.dedup();
                assert_eq!(keys.len(), count, "{group:?}");
            }
        }
    }

    #[test]
    fn spanish_view_menu_mnemonics_stay_unique_with_new_submenus() {
        let mut keys: Vec<char> = VIEW_COMMANDS
            .map(|v| v.1)
            .into_iter()
            .chain(["Tool &panel", "Workspace &color", "Lan&guage"])
            .flat_map(|label| mnemonics(translate(label)))
            .collect();
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count, "{keys:?}");
    }

    #[test]
    fn unknown_text_passes_through() {
        for text in [
            "Ink 1",
            "Layer 2 of 2 · Ink 1 · #FF0000 · Hidden",
            "",
            "&Undo\tCtrl+Q",
        ] {
            assert_eq!(translate(text), text);
        }
    }

    #[test]
    fn fill_reproduces_english_formats_and_inserts_values_once() {
        let (size, rgb, opacity, softness) = (4.5f32, 0xff0000u32, 50., 20.);
        assert_eq!(
            fill(
                "{0} px · opacity {1}% · softness {2}%{3}",
                &[
                    &size.to_string(),
                    &format!("{opacity:.0}"),
                    &format!("{softness:.0}"),
                    " · alpha locked"
                ]
            ),
            format!("{size} px · opacity {opacity:.0}% · softness {softness:.0}% · alpha locked")
        );
        assert_eq!(
            fill(
                "Brush {0} px · #{1}",
                &[&size.to_string(), &format!("{rgb:06X}")]
            ),
            format!("Brush {size} px · #{rgb:06X}")
        );
        // A user-chosen name that looks like a placeholder is inserted literally.
        assert_eq!(fill("Delete “{0}”?", &["{0}{1}"]), "Delete “{0}{1}”?");
        assert_eq!(
            fill(translate("Delete “{0}”?"), &["{0}{1}"]),
            "¿Eliminar «{0}{1}»?"
        );
        assert_eq!(
            fill(
                translate("Replace “{0}” with your current tool settings?"),
                &["a{b}"]
            ),
            "¿Reemplazar «a{b}» con los ajustes actuales de la herramienta?"
        );
        assert_eq!(fill("{x} {0}", &["1"]), "{x} 1");
    }
}
