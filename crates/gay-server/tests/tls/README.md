A test CA (`ca.pem`, its key thrown away), a certificate it signed for
localhost and 127.0.0.1 (`cert.pem`, P-256, 100 years) and that
certificate's key (`key.pem`), for tests/server.rs's `--tls` test and the
tls-pem fuzz seeds. Test use only: the key is public.

    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout ca-key.pem \
      -out ca.pem -days 36500 -subj "/CN=gay-server test CA"
    openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout key.pem -out leaf.csr -subj "/CN=localhost"
    printf "subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\n" > ext.cnf
    openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca-key.pem -CAcreateserial -out cert.pem -days 36500 -extfile ext.cnf
