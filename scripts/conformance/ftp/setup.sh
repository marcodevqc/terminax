#!/bin/sh
# Shared by both images: the test user, the test certificate and the files the tests list.
set -e
echo 'dave:interop-pw' | chpasswd
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=ftp-interop \
  -keyout /etc/ssl/private/ftp.key -out /etc/ssl/certs/ftp.pem 2>/dev/null
mkdir -p /srv/anon && echo 'hello anonymous' > /srv/anon/readme.txt
cd /home/dave && mkdir sub norestart && echo hidden > .dotfile && ln -s sub link
printf 'x' > "$(printf 'caf\351.txt')"
chown -R dave:dave /home/dave
