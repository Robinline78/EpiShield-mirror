package config

import (
	"errors"
	"os"
)

type Config struct {
	DatabaseURL string
	ListenAddr  string
}

func Load() (Config, error) {
	var cfg Config = Config{DatabaseURL: os.Getenv("DATABASE_URL"),
		ListenAddr: os.Getenv("LISTEN_ADDR")}

	if cfg.DatabaseURL == "" {
		return cfg, errors.New("DATABASE_URL is missing")
	}
	if cfg.ListenAddr == "" {
		cfg.ListenAddr = ":8080"
	}
	return cfg, nil
}
