//! Lee los sitios de FileZilla, de su propio archivo o de uno exportado.

use base64::{engine::general_purpose::STANDARD, Engine};
use roxmltree::{Document, Node};

use crate::{
    engine::Protocol,
    error::{AppError, Result},
    sites::{Incoming, Site},
};

/// Sitios que se entienden y nombres de los que no.
pub fn parse(xml: &str) -> Result<(Vec<Incoming>, Vec<String>)> {
    let document = Document::parse(xml.trim_start_matches('\u{feff}'))
        .map_err(|_| AppError::other("El archivo no se puede leer. Puede que esté dañado."))?;
    let root = document.root_element();
    if !root.has_tag_name("FileZilla3") {
        return Err(AppError::other("Ese archivo no es de FileZilla."));
    }
    let (mut sites, mut unknown) = (Vec::new(), Vec::new());
    // Los sitios pueden estar en carpetas, unas dentro de otras.
    for server in root.descendants().filter(|n| n.has_tag_name("Server")) {
        let inside = server.ancestors().skip(1).any(|n| n.has_tag_name("Servers"));
        if !inside {
            continue;
        }
        match site(server) {
            Ok(site) => sites.push(site),
            Err(name) => unknown.push(name),
        }
    }
    Ok((sites, unknown))
}

fn text<'a>(node: Node<'a, '_>, tag: &str) -> &'a str {
    node.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.text()).unwrap_or_default().trim()
}

fn filled(text: &str) -> Option<String> {
    Some(text.to_owned()).filter(|t| !t.is_empty())
}

fn site(server: Node) -> std::result::Result<Incoming, String> {
    let host = text(server, "Host");
    let name = filled(text(server, "Name")).unwrap_or_else(|| host.to_owned());
    let mut group = String::new();
    // El nombre de una carpeta es el texto suelto que lleva dentro.
    for folder in server.ancestors().filter(|n| n.has_tag_name("Folder")) {
        let mut texts = folder.children().filter(|n| n.is_text()).filter_map(|n| n.text()).map(str::trim);
        if let Some(label) = texts.find(|t| !t.is_empty()) {
            group = if group.is_empty() { label.to_owned() } else { format!("{label}/{group}") };
        }
    }
    let (protocol, port) = match text(server, "Protocol") {
        // FileZilla cifra este tipo siempre que el servidor lo admite.
        "" | "0" | "4" => (Protocol::Ftps, 21),
        "1" => (Protocol::Sftp, 22),
        "3" => (Protocol::FtpsImplicit, 990),
        "6" => (Protocol::Ftp, 21),
        _ => return Err(name),
    };
    if host.is_empty() {
        return Err(name);
    }
    let kind = text(server, "Logontype");
    let user = if kind == "0" { "anonymous" } else { text(server, "User") };
    let password = server.children().find(|n| n.has_tag_name("Pass")).and_then(|pass| {
        let value = pass.text()?;
        match pass.attribute("encoding") {
            None => Some(value.to_owned()),
            Some("base64") => String::from_utf8(STANDARD.decode(value.trim()).ok()?).ok(),
            // Cifrada con la contraseña maestra de FileZilla.
            Some(_) => None,
        }
    });
    let key_file = if kind == "5" { filled(text(server, "Keyfile")) } else { None };
    Ok(Incoming {
        password: password.filter(|p| !p.is_empty() && kind != "0"),
        site: Site {
            id: String::new(),
            name,
            protocol,
            host: host.to_owned(),
            port: text(server, "Port").parse().ok().filter(|p| *p != 0).unwrap_or(port),
            user: user.to_owned(),
            key_file,
            remote_dir: remote_dir(text(server, "RemoteDir")),
            local_dir: filled(text(server, "LocalDir")),
            group: filled(&group),
            color: None,
            read_only: false,
            direct: false,
            shared: false,
            has_password: false,
        },
    })
}

/// FileZilla guarda las rutas como «tipo prefijo largo nombre largo nombre…»: `1 0 3 var 3 www`.
fn remote_dir(text: &str) -> Option<String> {
    let mut rest = text.strip_prefix("1 0").or_else(|| text.strip_prefix("0 0"))?;
    let mut path = String::new();
    while !rest.is_empty() {
        let (length, tail) = rest.strip_prefix(' ')?.split_once(' ')?;
        // En Windows cuenta unidades de UTF-16.
        let mut left: usize = length.parse().ok()?;
        let end = tail
            .char_indices()
            .find(|(_, c)| {
                let done = left == 0;
                left = left.saturating_sub(c.len_utf16());
                done
            })
            .map_or(tail.len(), |(at, _)| at);
        path.push('/');
        path.push_str(&tail[..end]);
        rest = &tail[end..];
    }
    Some(if path.is_empty() { "/".into() } else { path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sites_in_folders() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<FileZilla3 version="3.66.5" platform="windows">
  <Servers>
    <Folder expanded="1">Clientes
      <Server>
        <Host>ftp.ejemplo.es</Host><Port>21</Port><Protocol>0</Protocol><Type>0</Type>
        <User>ana</User><Pass encoding="base64">Y2xhdmUtw7E=</Pass><Logontype>1</Logontype>
        <Name>Tienda</Name><LocalDir>C:\web</LocalDir><RemoteDir>1 0 3 var 9 a&#241;o nuevo</RemoteDir>
      </Server>
    </Folder>
    <Server>
      <Host>ssh.ejemplo.es</Host><Port>2222</Port><Protocol>1</Protocol>
      <User>luis</User><Keyfile>C:\id.ppk</Keyfile><Logontype>5</Logontype><Name>Clave</Name>
    </Server>
    <Server>
      <Host>x</Host><Protocol>1</Protocol><User>u</User><Pass encoding="crypt" pubkey="a">zz</Pass>
      <Logontype>1</Logontype>
    </Server>
    <Server><Host>s3.amazonaws.com</Host><Protocol>7</Protocol><Name>Copias</Name></Server>
  </Servers>
</FileZilla3>"#;
        let (sites, unknown) = parse(xml).unwrap();
        assert_eq!(unknown, ["Copias"]);
        let [shop, key, locked] = &sites[..] else { panic!("{}", sites.len()) };
        assert_eq!((shop.site.name.as_str(), shop.site.protocol), ("Tienda", Protocol::Ftps));
        assert_eq!((shop.site.group.as_deref(), key.site.group.as_deref()), (Some("Clientes"), None));
        assert_eq!(shop.password.as_deref(), Some("clave-ñ"));
        assert_eq!(shop.site.remote_dir.as_deref(), Some("/var/año nuevo"));
        assert_eq!(shop.site.local_dir.as_deref(), Some("C:\\web"));
        assert_eq!((key.site.port, key.site.key_file.as_deref()), (2222, Some("C:\\id.ppk")));
        assert_eq!((locked.site.name.as_str(), locked.site.port, &locked.password), ("x", 22, &None));
        assert!(parse("<otro/>").is_err());
    }

    #[test]
    fn decodes_remote_folders() {
        assert_eq!(remote_dir("1 0").as_deref(), Some("/"));
        assert_eq!(remote_dir("1 0 4 home 3 a b").as_deref(), Some("/home/a b"));
        assert_eq!(remote_dir(""), None);
        assert_eq!(remote_dir("1 0 x"), None);
    }
}
