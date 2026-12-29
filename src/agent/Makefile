##
## EPITECH PROJECT, 2026
## EpiShield-mirror
## File description:
## Makefile
##

all: build

build:
	cargo build

release:
	cargo build --release --locked

run:
	cargo run

test:
	cargo test --locked

lint:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

fmt:
	cargo fmt

docker:
	docker build -t epishield-agent .

clean:
	cargo clean

re: clean build

.PHONY: all build release run test lint fmt docker clean re
