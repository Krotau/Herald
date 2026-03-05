#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
CERT_DIR="${CERT_DIR:-$ROOT_DIR/certs}"
mkdir -p "$CERT_DIR"

# CA
openssl genrsa -out "$CERT_DIR/ca.key" 4096
openssl req -x509 -new -nodes -key "$CERT_DIR/ca.key" -sha256 -days 3650 \
  -subj "/CN=Herald-Local-CA" -out "$CERT_DIR/ca.crt"

# Server cert (for scout-tls service)
cat > "$CERT_DIR/server.cnf" <<'EOF'
[ req ]
default_bits       = 2048
prompt             = no
default_md         = sha256
distinguished_name = dn
req_extensions     = req_ext

[ dn ]
CN = scout-tls

[ req_ext ]
subjectAltName = @alt_names
extendedKeyUsage = serverAuth

[ alt_names ]
DNS.1 = scout
DNS.2 = herald-scout
DNS.3 = scout-tls
DNS.4 = herald-scout-tls
DNS.5 = localhost
EOF

openssl genrsa -out "$CERT_DIR/scout-server.key" 2048
openssl req -new -key "$CERT_DIR/scout-server.key" -out "$CERT_DIR/scout-server.csr" -config "$CERT_DIR/server.cnf"
openssl x509 -req -in "$CERT_DIR/scout-server.csr" -CA "$CERT_DIR/ca.crt" -CAkey "$CERT_DIR/ca.key" -CAcreateserial \
  -out "$CERT_DIR/scout-server.crt" -days 825 -sha256 -extensions req_ext -extfile "$CERT_DIR/server.cnf"

# Client cert (for Herald gateway)
cat > "$CERT_DIR/client.cnf" <<'EOF'
[ req ]
default_bits       = 2048
prompt             = no
default_md         = sha256
distinguished_name = dn
req_extensions     = req_ext

[ dn ]
CN = herald-gateway

[ req_ext ]
extendedKeyUsage = clientAuth
EOF

openssl genrsa -out "$CERT_DIR/herald-client.key" 2048
openssl req -new -key "$CERT_DIR/herald-client.key" -out "$CERT_DIR/herald-client.csr" -config "$CERT_DIR/client.cnf"
openssl x509 -req -in "$CERT_DIR/herald-client.csr" -CA "$CERT_DIR/ca.crt" -CAkey "$CERT_DIR/ca.key" -CAcreateserial \
  -out "$CERT_DIR/herald-client.crt" -days 825 -sha256 -extensions req_ext -extfile "$CERT_DIR/client.cnf"

cat "$CERT_DIR/herald-client.crt" "$CERT_DIR/herald-client.key" > "$CERT_DIR/herald-client.pem"

# Herald server cert (for HTTPS dashboard)
cat > "$CERT_DIR/herald-server.cnf" <<'EOF'
[ req ]
default_bits       = 2048
prompt             = no
default_md         = sha256
distinguished_name = dn
req_extensions     = req_ext

[ dn ]
CN = herald-gateway

[ req_ext ]
subjectAltName = @alt_names
extendedKeyUsage = serverAuth

[ alt_names ]
DNS.1 = herald-gateway
DNS.2 = localhost
IP.1 = 127.0.0.1
EOF

openssl genrsa -out "$CERT_DIR/herald-server.key" 2048
openssl req -new -key "$CERT_DIR/herald-server.key" -out "$CERT_DIR/herald-server.csr" -config "$CERT_DIR/herald-server.cnf"
openssl x509 -req -in "$CERT_DIR/herald-server.csr" -CA "$CERT_DIR/ca.crt" -CAkey "$CERT_DIR/ca.key" -CAcreateserial \
  -out "$CERT_DIR/herald-server.crt" -days 825 -sha256 -extensions req_ext -extfile "$CERT_DIR/herald-server.cnf"

echo "mTLS certs generated in $CERT_DIR"
