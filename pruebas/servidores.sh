#!/bin/bash
# Levanta en este equipo (Linux, como root) servidores reales para tests/servidores.rs:
#   2121 FTP y FTPS explícito · 2123 FTPS explícito obligatorio, con sesión TLS reutilizada
#   2990 FTPS implícito · 2122 FTP con una sola conexión por cliente · 2222 SFTP
# Requiere vsftpd y openssh-server. Uso: servidores.sh DIRECTORIO_DE_TRABAJO
set -euo pipefail
work=$(mkdir -p "$1" && cd "$1" && pwd)
user=ftpprueba
id $user >/dev/null 2>&1 || useradd -m -s /bin/bash $user
echo "$user:clave-ñ-1" | chpasswd
grep -qx /bin/bash /etc/shells || echo /bin/bash >> /etc/shells
mkdir -p /var/run/vsftpd/empty /run/sshd

openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj /CN=localhost \
  -keyout "$work/tls.pem" -out "$work/cert.pem" 2>/dev/null
cat "$work/cert.pem" >> "$work/tls.pem"

ftp() { # nombre puerto opciones...
  local conf="$work/$1.conf"; shift
  printf '%s\n' "listen=YES" "listen_port=$1" "background=NO" "local_enable=YES" "write_enable=YES" \
    "anonymous_enable=NO" "local_umask=022" "secure_chroot_dir=/var/run/vsftpd/empty" \
    "pam_service_name=vsftpd" "utf8_filesystem=YES" "seccomp_sandbox=NO" "idle_session_timeout=300" \
    "${@:2}" > "$conf"
  vsftpd "$conf" & echo $! >> "$work/pids"
}
tls=(ssl_enable=YES "rsa_cert_file=$work/tls.pem" ssl_ciphers=HIGH)
: > "$work/pids"
ftp mixto 2121 "${tls[@]}" force_local_data_ssl=NO force_local_logins_ssl=NO require_ssl_reuse=NO
ftp estricto 2123 "${tls[@]}" force_local_data_ssl=YES force_local_logins_ssl=YES require_ssl_reuse=YES
ftp implicito 2990 "${tls[@]}" implicit_ssl=YES require_ssl_reuse=YES
ftp unico 2122 max_per_ip=1

rm -f "$work"/ssh_host "$work"/ssh_host.pub "$work"/id "$work"/id.pub
ssh-keygen -q -t ed25519 -N '' -f "$work/ssh_host"
ssh-keygen -q -t rsa -b 2048 -N 'frase' -f "$work/id"
install -d -o $user -m 700 "/home/$user/.ssh"
install -o $user -m 600 "$work/id.pub" "/home/$user/.ssh/authorized_keys"
cat > "$work/sshd.conf" <<C
Port 2222
HostKey $work/ssh_host
PidFile $work/sshd.pid
UsePAM yes
PasswordAuthentication yes
Subsystem sftp internal-sftp
C
$(command -v sshd) -f "$work/sshd.conf" -E "$work/sshd.log"
chmod 644 "$work/id"
echo "Servidores listos. Procesos en $work/pids y $work/sshd.pid"
