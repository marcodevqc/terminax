# A throwaway OpenSSH server for the interop suite (ssh-interop.sh). Test-only users and
# secrets; never expose it beyond 127.0.0.1.
FROM debian:bookworm-slim

RUN apt-get update \
 && apt-get install -y --no-install-recommends openssh-server libpam-google-authenticator \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd \
 && useradd -m -s /bin/bash alice && echo 'alice:interop-pw' | chpasswd \
 && useradd -m -s /bin/bash bob && echo 'bob:interop-pw' | chpasswd \
 && yes 'terminax interop flood line 0123456789abcdefghijklmnopqrstuvwxyz' | head -c 100000000 > /srv/big.txt \
 && mkdir /srv/many && cd /srv/many && seq -f 'f%05g' 50000 | xargs touch

COPY crates/terminax-core/src/ssh/testkeys/*.pub /tmp/keys/
RUN install -d -m 700 -o alice -g alice /home/alice/.ssh \
 && cat /tmp/keys/*.pub > /home/alice/.ssh/authorized_keys \
 && chown alice:alice /home/alice/.ssh/authorized_keys && chmod 600 /home/alice/.ssh/authorized_keys

# bob logs in with keyboard-interactive: his password, then a TOTP code (secret in the test).
COPY scripts/conformance/ssh/google_authenticator /home/bob/.google_authenticator
RUN chown bob:bob /home/bob/.google_authenticator && chmod 400 /home/bob/.google_authenticator

COPY scripts/conformance/ssh/sshd_config /etc/ssh/sshd_config
COPY scripts/conformance/ssh/pam-sshd /etc/pam.d/sshd

# Fresh host keys per container, so each server (and each restart) has its own.
CMD ["sh", "-c", "rm -f /etc/ssh/ssh_host_* && ssh-keygen -A >/dev/null && exec /usr/sbin/sshd -D -e"]
