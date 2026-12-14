# Ocena gotowości do release'u

Stan na 14 grudnia 2026 r. — **projekt nie jest jeszcze gotowy do publicznego wydania**.

## Sprawdzone

- `cargo test` — 7 testów integrujących operacje z tymczasowymi repozytoriami Git; wszystkie zaliczone.
- `npm run build` — sprawdzenie TypeScript i produkcyjny build Vite; zaliczone.
- `npm run tauri build -- --bundles deb,rpm` — frontend, zoptymalizowany binarny build Linuksa oraz pakiety `.deb` i `.rpm` zaliczone. Pakiety mają poprawny opis, ale zawierają placeholder `Maintainer: you`. Instalatorów nie uruchamiano.
- Próba domyślnego `npm run tauri build` — AppImage nie powstał; bundlowanie zakończyło się `failed to run linuxdeploy`.
- Konfiguracja Tauri ma bundling włączony i ikony dla głównych formatów. Nie znaleziono workflow CI.
- README uzupełniono o konfigurację, podstawowe użycie, ograniczenia i wyniki sprawdzenia platform.
- Repozytorium nie zawiera pliku `LICENSE`.

## Blokery release'u

| Bloker | Dlaczego blokuje | Wymagane działanie |
|---|---|---|
| Brak licencji projektu | Odbiorcy nie mają określonych praw do używania i rozpowszechniania kodu. | Właściciel projektu wybiera licencję; następnie dodać jej tekst i informację do README. |
| Brak selekcji pojedynczych linii | Obecnie można stage/unstage/discard całe pliki i hunki. Obiecany workflow linii nie jest gotowy. | Zaimplementować bezpieczną obsługę linii i testy rzeczywistego indexu/working tree, w tym mieszanych zmian. |
| Niepełny zakres discard | Discard całego pliku i hunka działa; discard wybranych linii jeszcze nie istnieje. | Dodać discard linii z walidacją aktualnego diffu oraz testami braku zmian poza wyborem. |
| Nieuzupełnione dane wydawcy | W wygenerowanym pakiecie nadal widnieje maintainer `you`. | Ustawić wydawcę/maintainera zgodnie z nazwą, której właściciel chce używać publicznie, a potem sprawdzić metadane odtworzonych pakietów. |
| Brak CI i macierzy platform | Nie ma powtarzalnej walidacji zmian ani potwierdzonych artefaktów dla deklarowanych systemów. | Dodać CI dla testów i buildów; ustalić pierwszą wspieraną platformę i sprawdzić jej artefakt instalacyjny. |
| CSP wyłączone w konfiguracji | `csp` ma wartość `null`; polityka bezpieczeństwa treści nie ogranicza źródeł. | Ustawić i zweryfikować politykę zgodną z zasobami aplikacji przed publikacją. |
| Brak ręcznej próby aplikacji i instalatora | Build nie potwierdza pełnego UX, instalacji, uruchomienia ani zachowania przy błędach Git. | Przejść checklisty ręczne w Todoist na czystym profilu i tymczasowych repozytoriach; zainstalować i uruchomić artefakt. |

## Usprawnienia do odłożenia

- Podpisywanie instalatorów i automatyczne publikowanie artefaktów po zatwierdzeniu release'u.
- Rozszerzenie macierzy CI o systemy, które nie będą częścią pierwszego wydania.
- Dodatkowe operacje remote (fetch/push/pull), jeśli nie zostaną zadeklarowane jako funkcja pierwszego release'u.
- Rozbudowa widoku historii poza stabilny, podstawowy workflow.

## Zakres platform

Konfiguracja Tauri ma `targets: "all"`, ale samo ustawienie nie potwierdza działających buildów. W tej ocenie można potwierdzić wyłącznie build binarny Linuksa oraz utworzenie pakietów `.deb`/`.rpm`; AppImage nie powstał, a Windows i macOS nie były budowane. Nie należy jeszcze deklarować wsparcia dla platform bez builda, instalacji i ręcznej weryfikacji. Możliwy jest pierwszy release ograniczony do zweryfikowanych formatów Linuksa.

## Uwagi do obecnego workflow

Stage/unstage całego pliku oraz stage/unstage/discard hunków ponownie odczytują stan repozytorium i odrzucają nieaktualny token diffu. Operacje blokują pliki konfliktowe. Commit używa indexu i po sukcesie odświeża historię oraz status. Te ścieżki mają testy na rzeczywistym indexie i working tree; potrzebują jeszcze ręcznej walidacji w aplikacji.
