CARGO ?= cargo
SRC := src
BIN := $(SRC)/target/release/isbd
IMAGE ?= isbd-mimuw-db:latest

.PHONY: all build run docker clean

all: build

build:
	cd $(SRC) && $(CARGO) build --release

run: build
	DB_DIR=db $(BIN)

docker:
	docker build -t $(IMAGE) .

clean:
	cd $(SRC) && $(CARGO) clean
