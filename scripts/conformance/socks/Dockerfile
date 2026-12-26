# Dante, the SOCKS5 server the interop suites run SSH, SFTP, FTP and Telnet through:
# port 1080 asks for no login, port 1081 for a user name and password (RFC 1929).
FROM alpine:3.20
RUN apk add --no-cache dante-server \
 && adduser -D -H -s /sbin/nologin proxyuser \
 && echo 'proxyuser:proxy-pw' | chpasswd
COPY sockd-open.conf sockd-auth.conf /etc/
CMD ["sh", "-c", "sockd -f /etc/sockd-open.conf -p /tmp/open.pid & exec sockd -f /etc/sockd-auth.conf -p /tmp/auth.pid"]
