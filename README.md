# Cliente FTP

Cliente de escritorio para Windows con FTP, FTPS (explícito e implícito) y SFTP. Rust, Tauri 2 y React.

- Varias conexiones a la vez, cada una en su pestaña.
- Sitios guardados, a la vista al abrir el programa y en cada pestaña nueva, con las contraseñas en el Administrador de credenciales de Windows.
- Importa los sitios de FileZilla. También se pueden exportar, sin contraseñas, para llevarlos a otro equipo.
- Cola de transferencias con pausa, reintentos automáticos y reanudación, también tras cerrar el programa.
- Varios archivos a la vez y límite de velocidad.
- Renombrar, borrar y cambiar permisos, también de carpetas enteras.
- Sincronizar carpetas, con vista previa de cada cambio.
- Editar archivos del servidor con el Bloc de notas o el editor que se elija.
- Árbol de carpetas de este equipo, como en el Explorador, y filtro por nombre en los dos paneles.
- Manual integrado (F1) y aviso cuando hay una versión nueva.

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
suya. Para publicar una:

1. Cambia el número en `package.json`, `src-tauri/Cargo.toml` y `src-tauri/tauri.conf.json`.
2. Compila el `.exe`.
3. En GitHub, crea una release con la etiqueta `v` más ese número, por ejemplo `v0.3.0`, y adjunta el
   `.exe`. Los borradores y las versiones preliminares no avisan.

## Cómo se comporta

- **Varios archivos a la vez.** Cada conexión abre hasta 8, según los ajustes, además de la que sirve
  para navegar. Si el servidor admite menos, usa las que deje.
- **Cola.** Lo que no ha terminado se guarda en pausa. Los borrados pendientes de una sincronización no
  se guardan, porque días después puede que ya no sobren: hay que volver a sincronizar.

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
archivos a medias, la cola, los ajustes y los datos de WebView2. Las contraseñas de los sitios están en el
Administrador de credenciales, con el nombre `ClienteFTP/…`. Las copias de los archivos que se editan
van a `%TEMP%\ClienteFTP`.
