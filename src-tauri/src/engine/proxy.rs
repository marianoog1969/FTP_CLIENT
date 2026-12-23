//! Conexiones a través de un proxy SOCKS5 o HTTP.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use super::CONNECT_TIMEOUT;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProxyKind {
    Socks5,
    /// HTTP con la orden CONNECT.
    Http,
}

#[derive(Clone)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

type Outcome<T> = std::result::Result<T, String>;

impl Proxy {
    /// Abre una conexión con `host`. El nombre lo resuelve el proxy: puede que aquí no se conozca.
    pub async fn connect(&self, host: &str, port: u16) -> Outcome<TcpStream> {
        let work = async {
            let mut stream = TcpStream::connect((self.host.as_str(), self.port)).await.map_err(|e| {
                format!("No se puede conectar con el proxy {}:{}: {e}", self.host, self.port)
            })?;
            let _ = stream.set_nodelay(true);
            match self.kind {
                ProxyKind::Socks5 => self.socks5(&mut stream, host, port).await?,
                ProxyKind::Http => self.http(&mut stream, host, port).await?,
            }
            Ok(stream)
        };
        tokio::time::timeout(CONNECT_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err(format!("El proxy {} no responde.", self.host)))
    }

    async fn socks5(&self, stream: &mut TcpStream, host: &str, port: u16) -> Outcome<()> {
        let lost = |e: std::io::Error| format!("El proxy ha cortado la conexión: {e}");
        let named = !self.user.is_empty();
        let hello: &[u8] = if named { &[5, 2, 0, 2] } else { &[5, 1, 0] };
        stream.write_all(hello).await.map_err(lost)?;
        let mut reply = [0u8; 2];
        stream.read_exact(&mut reply).await.map_err(lost)?;
        match reply {
            [5, 0] => {}
            [5, 2] if named => {
                let (user, password) = (self.user.as_bytes(), self.password.as_bytes());
                if user.len() > 255 || password.len() > 255 {
                    return Err("El usuario o la contraseña del proxy son demasiado largos.".into());
                }
                let mut login = vec![1, user.len() as u8];
                login.extend_from_slice(user);
                login.push(password.len() as u8);
                login.extend_from_slice(password);
                stream.write_all(&login).await.map_err(lost)?;
                stream.read_exact(&mut reply).await.map_err(lost)?;
                if reply[1] != 0 {
                    return Err("El proxy no acepta el usuario o la contraseña.".into());
                }
            }
            [5, _] => return Err("El proxy pide un usuario y una contraseña.".into()),
            _ => return Err("El proxy no es de tipo SOCKS5.".into()),
        }

        let mut request = vec![5, 1, 0];
        match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => {
                request.push(1);
                request.extend_from_slice(&ip.octets());
            }
            Ok(std::net::IpAddr::V6(ip)) => {
                request.push(4);
                request.extend_from_slice(&ip.octets());
            }
            Err(_) if host.len() <= 255 => {
                request.extend_from_slice(&[3, host.len() as u8]);
                request.extend_from_slice(host.as_bytes());
            }
            Err(_) => return Err("El nombre del servidor es demasiado largo.".into()),
        }
        request.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&request).await.map_err(lost)?;

        let mut head = [0u8; 4];
        stream.read_exact(&mut head).await.map_err(lost)?;
        if head[1] != 0 {
            let reason = match head[1] {
                2 => "no permite esa conexión",
                3 => "no llega a la red del servidor",
                4 => "no encuentra el servidor",
                5 => "dice que el servidor rechaza la conexión",
                6 => "ha agotado el tiempo de espera",
                _ => "no ha podido conectar",
            };
            return Err(format!("El proxy {reason} ({host}:{port})."));
        }
        // Detrás va la dirección de salida del proxy, que no hace falta.
        let length = match head[3] {
            1 => 4,
            4 => 16,
            3 => usize::from(stream.read_u8().await.map_err(lost)?),
            _ => return Err("El proxy ha enviado una respuesta que no se entiende.".into()),
        };
        let mut rest = vec![0u8; length + 2];
        stream.read_exact(&mut rest).await.map_err(lost)?;
        Ok(())
    }

    async fn http(&self, stream: &mut TcpStream, host: &str, port: u16) -> Outcome<()> {
        let lost = |e: std::io::Error| format!("El proxy ha cortado la conexión: {e}");
        if host.contains(|c: char| c.is_control() || c.is_whitespace()) {
            return Err("El nombre del servidor no es válido.".into());
        }
        let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
        let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
        if !self.user.is_empty() {
            let login = STANDARD.encode(format!("{}:{}", self.user, self.password));
            request.push_str(&format!("Proxy-Authorization: Basic {login}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).await.map_err(lost)?;
        // De uno en uno: lo que siga a la cabecera ya es del servidor.
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() > 16 << 10 {
                return Err("El proxy ha enviado una respuesta que no se entiende.".into());
            }
            head.push(stream.read_u8().await.map_err(lost)?);
        }
        let first = String::from_utf8_lossy(&head);
        let first = first.lines().next().unwrap_or_default();
        match first.split(' ').nth(1) {
            Some(code) if code.len() == 3 && code.starts_with('2') => Ok(()),
            Some("407") => Err("El proxy no acepta el usuario o la contraseña.".into()),
            Some("403" | "405") => Err(format!("El proxy no permite conectar con {target}.")),
            _ => Err(format!("El proxy no ha podido conectar con {target}: {first}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// Servidor que saluda nada más conectar, como los de FTP y SSH.
    async fn greeter() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                client.write_all(b"220 hola").await.unwrap();
            }
        });
        port
    }

    async fn relay(mut client: TcpStream, port: u16) {
        let mut server = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
    }

    async fn greeting(proxy: &Proxy, port: u16) -> Outcome<String> {
        let mut stream = proxy.connect("localhost", port).await?;
        let mut text = [0u8; 8];
        stream.read_exact(&mut text).await.unwrap();
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    fn proxy(kind: ProxyKind, port: u16, password: &str) -> Proxy {
        Proxy { kind, host: "127.0.0.1".into(), port, user: "ana".into(), password: password.into() }
    }

    #[tokio::test]
    async fn goes_through_socks5() {
        let target = greeter().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut hello = [0u8; 4];
                client.read_exact(&mut hello).await.unwrap();
                assert_eq!(hello, [5, 2, 0, 2]);
                client.write_all(&[5, 2]).await.unwrap();
                let mut login = [0u8; 9];
                client.read_exact(&mut login).await.unwrap();
                let good = &login == b"\x01\x03ana\x03abc";
                client.write_all(&[1, u8::from(!good)]).await.unwrap();
                if !good {
                    continue;
                }
                let mut request = [0u8; 5 + 9 + 2];
                client.read_exact(&mut request).await.unwrap();
                assert_eq!(&request[..14], b"\x05\x01\x00\x03\x09localhost");
                let port = u16::from_be_bytes([request[14], request[15]]);
                client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                tokio::spawn(relay(client, port));
            }
        });
        assert_eq!(greeting(&proxy(ProxyKind::Socks5, port, "abc"), target).await.unwrap(), "220 hola");
        let refused = greeting(&proxy(ProxyKind::Socks5, port, "xyz"), target).await;
        assert!(refused.unwrap_err().contains("contraseña"));
    }

    #[tokio::test]
    async fn goes_through_http() {
        let target = greeter().await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(client.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                assert!(head.starts_with(&format!("CONNECT localhost:{target} HTTP/1.1\r\n")));
                if !head.contains("Proxy-Authorization: Basic YW5hOmFiYw==\r\n") {
                    client.write_all(b"HTTP/1.1 407 Auth\r\n\r\n").await.unwrap();
                    continue;
                }
                client.write_all(b"HTTP/1.1 200 OK\r\nVia: x\r\n\r\n").await.unwrap();
                tokio::spawn(relay(client, target));
            }
        });
        assert_eq!(greeting(&proxy(ProxyKind::Http, port, "abc"), target).await.unwrap(), "220 hola");
        assert!(greeting(&proxy(ProxyKind::Http, port, "x"), target).await.unwrap_err().contains("contraseña"));
    }
}
