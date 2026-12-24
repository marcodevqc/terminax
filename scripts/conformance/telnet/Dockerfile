# The Telnet interop suite's server: busybox telnetd with a password login, and vim and htop
# to check full-screen programs follow a resize. Test-only credentials; bound to 127.0.0.1 by
# compose.yaml.
FROM alpine:3.21
RUN apk add --no-cache busybox-extras vim htop \
 && adduser -D -s /bin/sh alice && echo 'alice:interop-pw' | chpasswd
EXPOSE 23
CMD ["telnetd", "-F", "-p", "23", "-l", "/bin/login"]
