package token

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
)

func Generate() string {
	return rand.Text()
}

func Hash(t string) string {
	sum := sha256.Sum256([]byte(t))
	return hex.EncodeToString(sum[:])
}
