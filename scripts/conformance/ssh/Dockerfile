# A throwaway OpenSSH server for the interop suite (ssh-interop.sh). Test-only users and
# secrets; never expose it beyond 127.0.0.1.
FROM debian:bookworm-slim

RUN apt-get update \
 && apt-get install -y --no-install-recommends openssh-server libpam-google-authenticator procps xauth x11-utils \
 && rm -rf /var/lib/apt/lists/* \
 && mkdir -p /run/sshd \
 && useradd -m -s /bin/bash alice && echo 'alice:interop-pw' | chpasswd \
 && useradd -m -s /bin/bash bob && echo 'bob:interop-pw' | chpasswd \
 && useradd -m -s /bin/bash carol && echo 'carol:interop-pw' | chpasswd \
 && yes 'terminax interop flood line 0123456789abcdefghijklmnopqrstuvwxyz' | head -c 100000000 > /srv/big.txt \
 && mkdir /srv/many && cd /srv/many && seq -f 'f%05g' 50000 | xargs touch

COPY crates/terminax-core/src/ssh/testkeys/*.pub /tmp/keys/
# carol is for the transfer tests, which cut her connections (pkill, from procps).
RUN for u in alice carol; do \
      install -d -m 700 -o $u -g $u /home/$u/.ssh \
   && cat /tmp/keys/*.pub > /home/$u/.ssh/authorized_keys \
   && chown $u:$u /home/$u/.ssh/authorized_keys && chmod 600 /home/$u/.ssh/authorized_keys; \
    done

# bob logs in with keyboard-interactive: his password, then a TOTP code (secret in the test).
COPY scripts/conformance/ssh/google_authenticator /home/bob/.google_authenticator
RUN chown bob:bob /home/bob/.google_authenticator && chmod 400 /home/bob/.google_authenticator

# df hangs while /tmp/df-hang exists, as it does on a hung network mount (the Server Stats test).
RUN printf '#!/bin/sh\nwhile [ -e /tmp/df-hang ]; do sleep 1; done\nexec /usr/bin/df "$@"\n' \
      > /usr/local/bin/df && chmod 755 /usr/local/bin/df

COPY scripts/conformance/ssh/sshd_config /etc/ssh/sshd_config
COPY scripts/conformance/ssh/pam-sshd /etc/pam.d/sshd

# Fresh host keys per container, so each server (and each restart) has its own.
CMD ["sh", "-c", "rm -f /etc/ssh/ssh_host_* && ssh-keygen -A >/dev/null && exec /usr/sbin/sshd -D -e"]
