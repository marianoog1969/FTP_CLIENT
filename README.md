# Cliente FTP

Cliente de escritorio para Windows con FTP, FTPS (explícito e implícito) y SFTP. Rust, Tauri 2 y React.

- Varias conexiones a la vez, cada una en su pestaña.
- Sitios guardados, a la vista al abrir el programa y en cada pestaña nueva, con los usados hace poco arriba y con las contraseñas en el Administrador de credenciales de Windows.
- Sitios agrupados en carpetas, con color, modo de solo lectura y carpetas favoritas.
- Lista de sitios común en una carpeta de red, sin las contraseñas.
- Importa los sitios de FileZilla. También se pueden exportar para llevarlos a otro equipo, sin contraseñas o con ellas cifradas con una clave.
- Cola de transferencias con pausa, reintentos automáticos y reanudación, también tras cerrar el programa.
- Varios archivos a la vez, límite de velocidad, historial y aviso de Windows al terminar una transferencia larga.
- Estado de la conexión a la vista y aviso si se corta.
- Conexión a través de un proxy SOCKS5 o HTTP.
- Renombrar, borrar y cambiar permisos, también de carpetas enteras.
- Comparar las dos carpetas abiertas y sincronizarlas, con vista previa de cada cambio o de forma programada, también con el programa cerrado.
- Editar archivos del servidor con el Bloc de notas o el editor que se elija.
- Árbol de carpetas, filtro por nombre y búsqueda en subcarpetas en los dos paneles.
- Arrastrar entre paneles, desde el Explorador y hacia él, o copiar y pegar con el teclado.
- Vista previa de imágenes y textos, propiedades con el tamaño de cada carpeta y archivos ZIP en este equipo.
- Columnas a elegir, iconos de Windows o los del programa, tema claro u oscuro, color principal, tamaño del texto y densidad de la lista.
- Bienvenida de dos segundos al abrir, que se salta con un clic.
- Manual integrado (F1) y actualización desde el propio programa cuando hay una versión nueva.

Se distribuye como un único `.exe`, sin instalador. Necesita WebView2, que Windows 11 trae de serie.

## Compilar en Windows

Requiere Rust 1.94 o posterior (`rustup update`), las herramientas de C++ de Visual Studio y Node 22.

    npm install
    npm run tauri dev  # abrir la app en desarrollo
    npm run exe        # src-tauri\target\release\cliente-ftp.exe

## Compilar desde Linux

Requiere `mingw-w64` y el destino `x86_64-pc-windows-gnu` de Rust.

    npm install && npm run build
    cd src-tauri && cargo build --release --target x86_64-pc-windows-gnu --features custom-protocol

`src/webview_loader.rs` explica cómo se evita tener una DLL junto al programa en este caso.

## Pruebas

    cd src-tauri && cargo test
    # Contra servidores reales (Linux, root, vsftpd y openssh-server):
    pruebas/servidores.sh /tmp/srv
    cd src-tauri && FTP_PRUEBAS=/tmp/srv cargo test --test servidores

## Publicar una versión

El programa pregunta a GitHub por la última versión publicada (releases) y avisa si es mayor que la
suya. Al pulsar «Actualizar» baja el `.exe` de esa release, comprueba la huella SHA-256 que da GitHub y
sustituye el programa. Para publicar una:

1. Cambia el número en `package.json`, `src-tauri/Cargo.toml` y `src-tauri/tauri.conf.json`.
2. Compila el `.exe`.
3. En GitHub, crea una release con la etiqueta `v` más ese número, por ejemplo `v0.3.0`, y adjunta un
   solo `.exe`. Los borradores y las versiones preliminares no avisan.

## Cómo se comporta

- **Varios archivos a la vez.** Cada conexión abre hasta 8, según los ajustes, además de la que sirve
  para navegar. Si el servidor admite menos, usa las que deje.
- **Conexión.** Cada 30 segundos se comprueba que siga viva. Si se ha caído, el programa intenta
  reconectar una vez. Si no puede, avisa y no insiste hasta que se pida algo al servidor.
- **Cola.** Lo que no ha terminado se guarda en pausa. Los borrados pendientes de una sincronización no
  se guardan, porque días después puede que ya no sobren: hay que volver a sincronizar.
- **Sincronizaciones programadas.** Con el programa abierto las hace él. Con el programa cerrado, el
  Programador de tareas de Windows abre `cliente-ftp.exe --programadas`, que las hace sin ventana y se
  cierra. El encargo se llama «Cliente FTP - » más el nombre del usuario, no necesita permisos de
  administrador, se actualiza al abrir el programa y al cambiar las tareas, y desaparece si no queda
  ninguna activa. Hace falta tener la sesión iniciada, aunque esté bloqueada. No reemplazan nada que sea más reciente en el destino, y no borran si el origen está
  vacío.
- **Solo lectura.** Lo impide el motor, no solo la interfaz: ninguna orden de escritura llega al servidor.
- **Lista común.** Está en `sitios-comunes.json`, en la carpeta elegida, con una copia en cada equipo por
  si la red falla. La contraseña que guarda cada persona vale solo para el servidor con el que se guardó:
  si alguien cambia la dirección en la lista, se vuelve a pedir.
- **Reanudar.** Las bajadas se escriben en `nombre.parcial` hasta que están completas. Si una
  transferencia se corta o se cierra el programa, al repetirla los archivos de más de 1 MB (4 MB en
  las subidas) siguen donde estaban, siempre que el original no haya cambiado. Antes de continuar una
  subida se comprueba que el final de lo que hay en el servidor coincide.
- **Fechas.** Las copias conservan la fecha del original si el servidor lo permite. La sincronización
  compara tamaño y fecha.
- **Borrar.** Lo local va a la papelera. Lo del servidor se borra para siempre. Los enlaces se quitan
  sin tocar aquello a lo que apuntan.
- **Editar.** Los documentos e imágenes se abren con su programa habitual. Todo lo demás va siempre al
  editor de texto, porque abrir un `.js` o un `.bat` con su programa lo ejecutaría.

## Datos

En `%LOCALAPPDATA%\es.clienteftp.app`: huellas de los servidores aceptados, sitios (sin contraseñas),
favoritas, archivos a medias, la cola, el historial, las sincronizaciones programadas, los ajustes y los datos de WebView2. Las contraseñas de los sitios están en el
Administrador de credenciales, con el nombre `ClienteFTP/…`. Las copias de los archivos que se editan
van a `%TEMP%\ClienteFTP`.
