# Projekt 3 – wczytywanie CSV

Serwer REST z interfejsem z `pit/client/openapi1/api/openapi.yaml` (wersja 1.0.1). Dane tabel zapisywane są w formacie z projektu 2.

## Uruchomienie

Lokalnie: `make all`, potem `make run` (port 8080, dane w `db/`). Zmienne środowiskowe: `PORT`, `DB_DIR`.

Docker: `make docker` buduje obraz `isbd-mimuw-db:latest`.

```
docker run -p 8080:8080 -v <katalog z csv>:/data -v isbd-db:/var/lib/isbd isbd-mimuw-db
```

Pliki CSV podaje się w zapytaniu COPY jako ścieżki w kontenerze, np. `/data/people.csv`. Volumen na `/var/lib/isbd` jest potrzebny, żeby tabele przetrwały usunięcie kontenera.

Testy PIT (z katalogu `pit/`):

```
DB_RUN_DOCKER=true INTERFACE_VERSION=1 go test ./tests -db-memory 67108864
```

## Budowa

- `metastore.rs` – tabele i ich pliki, zapisywane w `DB_DIR/meta.json`; dane w `DB_DIR/data`
- `planner.rs` – zapytanie -> plan; SELECT otwiera pliki już tutaj, więc DELETE może je od razu usunąć
- `executor.rs` – COPY pisze do nowego pliku i dopiero na końcu dodaje go do tabeli; SELECT trzyma wynik w pamięci do `flushResult`
- `main.rs` – endpointy, zapytania wykonywane w osobnym wątku
- `batch.rs`, `encoding.rs`, `format.rs`, `reader.rs`, `writer.rs` – format z projektu 2

COPY bez `destinationColumns` wymaga tylu pól co kolumn w tabeli. Z `destinationColumns` i-te pole trafia do i-tej podanej kolumny, nadmiarowe pola są pomijane.
