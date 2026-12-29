package main

import (
	"context"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"epishield/server/internal/config"
	"epishield/server/internal/database"
	"epishield/server/internal/httpapi"
)

const (
	readHeaderTimeout = 5 * time.Second
	shutdownTimeout   = 10 * time.Second
)

type command func(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error

var commands = map[string]command{
	"serve":         runServe,
	"create-admin":  runCreateAdmin,
	"pairing-token": runPairingToken,
}

func main() {
	if err := run(os.Args[1:]); err != nil {
		log.Fatal(err)
	}
}

func run(args []string) error {
	name := "serve"
	if len(args) > 0 {
		name = args[0]
		args = args[1:]
	}
	cmd, ok := commands[name]
	if !ok {
		return fmt.Errorf("unknown command %q (available: serve, create-admin, pairing-token)", name)
	}

	cfg, err := config.Load()
	if err != nil {
		return fmt.Errorf("load config: %w", err)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	pool, err := database.Connect(ctx, cfg.DatabaseURL)
	if err != nil {
		return fmt.Errorf("connect database: %w", err)
	}

	defer pool.Close()
	log.Println("database connected")
	if err := database.Migrate(pool); err != nil {
		return fmt.Errorf("run migrations: %w", err)
	}
	log.Println("migrations applied")

	return cmd(ctx, cfg, pool, args)
}

func runServe(ctx context.Context, cfg config.Config, pool *pgxpool.Pool, args []string) error {
	api := httpapi.New(pool)
	srv := newHTTPServer(cfg.ListenAddr, api.Routes())
	return serve(ctx, srv)
}

func newHTTPServer(addr string, handler http.Handler) *http.Server {
	return &http.Server{
		Addr:              addr,
		Handler:           handler,
		ReadHeaderTimeout: readHeaderTimeout,
	}
}

func serve(ctx context.Context, srv *http.Server) error {
	errCh := make(chan error, 1)
	go listen(srv, errCh)

	select {
	case err := <-errCh:
		return fmt.Errorf("http server: %w", err)
	case <-ctx.Done():
		log.Println("shutting down")
	}
	return shutdown(srv)
}

func listen(srv *http.Server, errCh chan<- error) {
	log.Printf("listening on %s", srv.Addr)
	errCh <- srv.ListenAndServe()
}

func shutdown(srv *http.Server) error {
	ctx, cancel := context.WithTimeout(context.Background(), shutdownTimeout)
	defer cancel()
	return srv.Shutdown(ctx)
}
