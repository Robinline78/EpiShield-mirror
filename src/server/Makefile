TEST_DATABASE_URL ?= postgres://test:test@localhost:5433/test?sslmode=disable
TEST_COMPOSE = docker compose -f docker-compose.test.yml

.PHONY: build lint test test-down

build:
	go build ./...

lint:
	test -z "$$(gofmt -l .)"
	go vet ./...

test:
	$(TEST_COMPOSE) up -d --wait
	TEST_DATABASE_URL="$(TEST_DATABASE_URL)" go test -race ./...

test-down:
	$(TEST_COMPOSE) down
