#!/bin/sh
# One vsftpd per mode (each config is the common part plus its own lines), and ProFTPD.
tls='ssl_enable=YES
rsa_cert_file=/etc/ssl/certs/ftp.pem
rsa_private_key_file=/etc/ssl/private/ftp.key
allow_anon_ssl=YES
force_local_logins_ssl=YES
force_local_data_ssl=YES
require_ssl_reuse=YES
ssl_ciphers=HIGH'
mk() { { cat /vsftpd-common.conf; printf '%s\n' "$2"; } > "/etc/vsftpd-$1.run.conf"; }
mk plain "listen_port=2121
pasv_min_port=30000
pasv_max_port=30009"
mk explicit "listen_port=2122
pasv_min_port=30010
pasv_max_port=30019
$tls"
mk implicit "listen_port=2990
pasv_min_port=30020
pasv_max_port=30029
implicit_ssl=YES
$tls"
# Each vsftpd stays this shell's child: one vsftpd must never reap another's processes.
for m in plain explicit implicit; do vsftpd "/etc/vsftpd-$m.run.conf" & done
wait
