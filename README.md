# Cliente FTP

Cliente de escritorio para Windows con FTP, FTPS (explícito e implícito) y SFTP. Rust, Tauri 2 y React.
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

## Datos

En `%LOCALAPPDATA%\es.clienteftp.app`: huellas de los servidores aceptados, último servidor y usuario,
y los datos de WebView2. Las contraseñas no se guardan.
