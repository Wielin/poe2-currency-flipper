# POE2 Flipper

Kalkulator flipów na Currency Exchange w Path of Exile 2. Liczy i doradza; zlecenia w grze składasz sam.

## Uruchomienie

Wymagania: Windows 11, [Rust](https://rustup.rs) oraz Visual Studio Build Tools (C++ i Windows SDK). Smart App Control blokuje lokalnie zbudowane programy, więc musi być wyłączony.

```powershell
cargo build --release
.\target\release\poe2-flipper.exe
```

Testy: `cargo test`. Program czyta `config.toml` z folderu projektu, a dane zapisuje w `data\` (baza SQLite i pobrane godziny z API).

## Jak używać

1. Wpisz budżet w Ex, Divine lub Chaos oraz w goldzie. Program liczy trasy tylko od walut, w których masz budżet. Puste pole golda oznacza brak limitu.
2. Wpisz kontakt dla GGG i kliknij **Pobierz z API**. Adres trafia tylko do lokalnej bazy i do nagłówka zapytań do GGG, które tego wymaga.
3. Kliknij przedmiot z listy top 5, po czym otwórz go w grze na giełdzie.
4. Przy otwartym oknie giełdy naciśnij **F9**. Zrób osobny odczyt dla kupna (chcesz X, masz Exalted, Divine lub Chaos), sprzedaży (chcesz Exalted, Divine lub Chaos, masz X) i kursu Divine/Chaos na Exalted.
5. Zatwierdź odczyt klawiszem **F10** albo odrzuć go klawiszem **F8**, bez wychodzenia z gry. Przy kilku odczytach skróty dotyczą pierwszego z listy. Możesz też użyć przycisków w programie. Nic nie zmienia danych bez zatwierdzenia.

Gdy giełda pokazuje „No Stock”, odczyt ma napis „brak ofert”, a jego zatwierdzenie czyści zapisany kurs dla tego kierunku.

Przy odczycie kursor na chwilę sam najeżdża na „Market Ratio”, żeby gra pokazała listę ofert, a potem wraca na miejsce. Program niczego nie klika. Nie ruszaj wtedy myszą. Możesz to wyłączyć w `config.toml`: `read_trades = false`.

Z listy ofert program bierze do pięciu kursów razem z zapasem. Gdy najlepsza oferta się kończy, liczy dalej po następnej. Szósty wiersz (`< 1 : 51.75`) pomija, bo gra nie podaje w nim dokładnej ceny. Ręczna zmiana kursu kasuje zapisaną listę i oznacza nieograniczony zapas.

Bez listy ofert kurs Divine i Chaos na Exalted pochodzi z górnego pola „Market Ratio”, a ceny przedmiotów z kursu zlecenia, czyli z pola między ilościami. Gdy właściwego pola nie da się odczytać, program bierze drugie i pokazuje ostrzeżenie.

Jeśli przy odczycie masz otwarty ekwipunek, program odczyta też Twój gold, a zatwierdzenie wpisze go jako budżet golda. Przy zamkniętym ekwipunku budżet się nie zmienia.

Skróty zmienisz w `config.toml`, w sekcji `[ocr]`.

Przy kupnie wpisz w grze ilość, wtedy opłata w goldzie za sztukę policzy się sama. Wszystko możesz też wpisać ręcznie: `0,11`, `11/100` albo `11:100`.

## Co oznaczają wyniki

- Trasy są posortowane po zysku na 100 tys. golda. Stratne mają napis **STRATA**.
- „Bez powrotu na Ex” to wariant, w którym zostajesz w Divine lub Chaos innym niż waluta startowa. Zysk jest wtedy tylko wyceną.
- Zysk jest zawsze w Ex. Przy zakupie za Divine lub Chaos wydana waluta jest wyceniana po kursie z górnego paska, więc musi on być podany.
- „Limit ofert” oznacza, że znane oferty się kończą albo dalsze są już nieopłacalne. Program wybiera wtedy kwotę z największym zyskiem w Ex.
- Przy kroku z kilku ofert widać, ile sztuk przypada na każdy kurs, np. „1 po 48, 2 po 49”.
- Wycena waluty, na którą nic nie wymieniasz, używa najlepszego kursu, bez zapasu.
- Budżety są niezależne: każda trasa korzysta tylko ze swojej waluty startowej, a limit golda dotyczy każdej trasy osobno.
- Program kupuje tylko tyle sztuk, ile da się w całości sprzedać. Reszta waluty zostaje jako „niewydane”.

## Top 5: ograniczenia

- API GGG pokazuje tylko zakończone godziny, a ranking bierze medianę z sześciu, więc aktualna cena może być inna.
- To średnie z transakcji, a nie oferty, które na pewno dostaniesz.
- Ranking zakłada zakup za Ex.
- Opłat w goldzie za przedmioty nie ma w API, dlatego ranking ich nie uwzględnia.
- Każda godzina zawiera najwyżej 5000 rynków, więc czegoś może w niej brakować.
- Ranking pomija przedmioty z małym obrotem, z marżą powyżej 100% i takie, które w którejkolwiek godzinie były stratne. Progi są w `config.toml`.

## Zasady GGG

- Jedno naciśnięcie skrótu to jeden zrzut. Przytrzymanie klawisza go nie powtarza, a program nie czyta ekranu z timera.
- Zrzut powstaje tylko wtedy, gdy na wierzchu jest okno gry.
- Program nie steruje myszką ani klawiaturą, nie czyta pamięci gry i nie używa `/api/trade2` ani POESESSID.

Nazwy przedmiotów w `assets/item_names.json` pochodzą z [RePoE](https://repoe-fork.github.io/poe2/).

This product isn't affiliated with or endorsed by Grinding Gear Games in any way.
