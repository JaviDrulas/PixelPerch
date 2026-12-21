# Encargo: dos fallos de PixelPerch (2026-12-21)

Viene de la sesión de Alfred (fusión de Clotch en `Documents\Alfred\desktop`, ya terminada).
Repo: `Documents\PixelPerch-clotch` (fork, rama main, versión 1.2.7-alfred instalada y en marcha).
Gate: `cargo test --quiet`. Instalar: `scripts\install.ps1` (compila release y copia a `app\`).
Si tocas textos i18n: `NP_WRITE_KEYS=1 cargo test keys_txt` (keys.txt ordenado).
Al acabar: borrar este fichero en el mismo commit.

## Fallo 1 — la isla y la pantalla completa con dos monitores

Ajustes de Javi: Pantalla = «Seguir al mouse», «Ocultar en pantalla completa» = activado.
Comportamiento que quiere (sus palabras): "seguir al raton, si tengo está en la pantalla que
tiene algo a ventana completa, lo ocultas, pero si tengo el raton en otra pantalla que no tiene
nada a modo completo, ahi si la muestras. ya tiene algo de configuración parecida, pero no se
comporta del todo bien".
Ahora: cuando pone algo a pantalla completa en la segunda pantalla, la isla «se pierde»
(desaparece y no vuelve bien al mover el ratón a la otra pantalla).
Pista: la detección de pantalla completa debe ser POR MONITOR (el monitor donde está el ratón),
no global ni del monitor de la ventana en primer plano. Mirar `src/presence.rs`,
`src/monitors.rs`, `src/window/foreground.rs`, `src/app.rs`. Añadir test de la decisión
(monitor del ratón + qué monitores tienen pantalla completa -> mostrar/ocultar y dónde).

## Fallo 2 — la barra de tareas de PixelPerch no enseña algunos iconos de la bandeja

En la sección de iconos ocultos de la bandeja de PixelPerch faltan o salen mal iconos como
Wallpaper Engine y HyperBox (en la bandeja de Windows sí salen). Javi pide "una pasada" a la
barra de tareas en general. Mirar `src/taskbar/tray/{host,parse,mod}.rs`,
`src/taskbar/traybar.rs`. Hipótesis a comprobar: iconos de procesos elevados/de 32 bits,
iconos que se registran antes que PixelPerch (falta re-enumerar con TaskbarCreated),
o HICON que no se convierte bien (máscara/sin canal alfa).

## Cómo probar
No simular teclado/ratón sin comprobar antes que Javi no está jugando. Pedirle a Javi la
prueba con dos pantallas (unos 2 min) tras instalar.
