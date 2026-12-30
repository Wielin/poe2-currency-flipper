use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, RichText, Ui};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use poe2_flipper::book::Book;
use poe2_flipper::config::Config;
use poe2_flipper::engine::{Budget, Currency, Prices, RouteResult, Step, evaluate};
use poe2_flipper::market::{Candidate, Hour, ItemNames, rank};
use poe2_flipper::rate::{Fraction, exact_text, format_fraction, parse_positive};
use poe2_flipper::reading::{PriceField, Reading, parse_count};
use poe2_flipper::store::{Quote, Store};
use poe2_flipper::{api, capture, ocr, scan};

const GAIN: Color32 = Color32::from_rgb(110, 200, 120);
const LOSS: Color32 = Color32::from_rgb(235, 105, 95);
const WARNING: Color32 = Color32::from_rgb(235, 180, 80);

const CURRENCY_RATES: &str = "";
const FEE: &str = "fee";
const BUDGET_EX: &str = "budget_ex";
const BUDGET_DIVINE: &str = "budget_divine";
const BUDGET_CHAOS: &str = "budget_chaos";
const BUDGET_GOLD: &str = "budget_gold";
const CONTACT: &str = "api_contact";
const CONTACT_HELP: &str = "GGG wymaga, żeby program pytający ich API podawał kontakt do autora.\n\
    Adres zostaje na tym komputerze i trafia tylko do GGG, w nagłówku zapytania.\n\
    To nie jest logowanie do konta gry.";

fn key(field: PriceField) -> &'static str {
    match field {
        PriceField::ItemCostEx => "cost_ex",
        PriceField::ItemCostDivine => "cost_divine",
        PriceField::ItemCostChaos => "cost_chaos",
        PriceField::ItemSellsEx => "sells_ex",
        PriceField::ItemSellsDivine => "sells_divine",
        PriceField::ItemSellsChaos => "sells_chaos",
        PriceField::DivineSellsEx => "divine_sells_ex",
        PriceField::ChaosSellsEx => "chaos_sells_ex",
    }
}

fn offers_key(key: &str) -> String {
    format!("{key}_offers")
}

enum Message {
    Hours(Result<Vec<Hour>, String>),
    Reading(Result<Reading, String>),
    /// Skrót: `true` zatwierdza, `false` odrzuca najstarszy oczekujący odczyt.
    Decision(bool),
}

/// Pole formularza powiązane z ostatnim zapisem w bazie.
struct Input {
    label: &'static str,
    key: &'static str,
    text: String,
    saved: Option<Quote>,
    /// Oferty z ostatniego odczytu; ręczna zmiana kursu je kasuje.
    offers: Option<Book>,
}

impl Input {
    fn new(label: &'static str, key: &'static str) -> Self {
        Self {
            label,
            key,
            text: String::new(),
            saved: None,
            offers: None,
        }
    }

    /// Bez listy ofert, albo gdy wpisany kurs do niej nie pasuje, zapas jest nieograniczony.
    fn price(&self) -> Option<Book> {
        let price = parse_positive(&self.text).ok()?;
        let offers = self.offers.clone().filter(|o| o.best() == price);
        Some(offers.unwrap_or_else(|| price.into()))
    }
}

struct Form {
    item: String,
    cost_ex: Input,
    cost_divine: Input,
    cost_chaos: Input,
    sells_divine: Input,
    sells_chaos: Input,
    sells_ex: Input,
    fee: Input,
}

impl Form {
    fn new(item: String) -> Self {
        Self {
            item,
            cost_ex: Input::new("Kupno: ile Ex za 1 szt.", key(PriceField::ItemCostEx)),
            cost_divine: Input::new(
                "Kupno: ile Divine za 1 szt.",
                key(PriceField::ItemCostDivine),
            ),
            cost_chaos: Input::new("Kupno: ile Chaos za 1 szt.", key(PriceField::ItemCostChaos)),
            sells_divine: Input::new(
                "Sprzedaż: ile Divine za 1 szt.",
                key(PriceField::ItemSellsDivine),
            ),
            sells_chaos: Input::new(
                "Sprzedaż: ile Chaos za 1 szt.",
                key(PriceField::ItemSellsChaos),
            ),
            sells_ex: Input::new("Sprzedaż: ile Ex za 1 szt.", key(PriceField::ItemSellsEx)),
            fee: Input::new("Opłata: gold za 1 szt.", FEE),
        }
    }

    fn inputs(&mut self) -> [&mut Input; 7] {
        [
            &mut self.cost_ex,
            &mut self.cost_divine,
            &mut self.cost_chaos,
            &mut self.sells_divine,
            &mut self.sells_chaos,
            &mut self.sells_ex,
            &mut self.fee,
        ]
    }
}

pub struct FlipperApp {
    config: Config,
    data_dir: PathBuf,
    store: Store,
    names: ItemNames,
    messages: Receiver<Message>,
    sender: Sender<Message>,
    _hotkeys: Option<GlobalHotKeyManager>,

    budget_ex: String,
    budget_divine: String,
    budget_chaos: String,
    budget_gold: String,
    contact: String,
    divine: Input,
    chaos: Input,
    form: Option<Form>,
    items: Vec<String>,
    search: String,

    hours: Vec<Hour>,
    candidates: Vec<Candidate>,
    loading: bool,
    readings: Vec<Reading>,
    status: Option<String>,
}

impl FlipperApp {
    pub fn new(ctx: &egui::Context) -> Result<Self, String> {
        ctx.set_theme(egui::Theme::Dark);
        ctx.set_zoom_factor(1.1);
        let (config, root) = Config::load()?;
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Nie mogę utworzyć folderu data: {e}"))?;
        let store = Store::open(&data_dir.join("flipper.db"))
            .map_err(|e| format!("Nie mogę otworzyć bazy danych: {e}"))?;
        let mut app = Self::with_store(config, data_dir, store);
        let (manager, errors) =
            register_hotkeys(&app.config, &app.names, app.sender.clone(), ctx.clone());
        app._hotkeys = manager;
        if !errors.is_empty() {
            app.status = Some(errors.join("\n"));
        }
        Ok(app)
    }

    fn with_store(config: Config, data_dir: PathBuf, store: Store) -> Self {
        let (sender, messages) = channel();
        let setting = |key| store.setting(key).ok().flatten().unwrap_or_default();
        let mut app = Self {
            budget_ex: setting(BUDGET_EX),
            budget_divine: setting(BUDGET_DIVINE),
            budget_chaos: setting(BUDGET_CHAOS),
            budget_gold: setting(BUDGET_GOLD),
            contact: setting(CONTACT),
            divine: Input::new("1 Divine =", key(PriceField::DivineSellsEx)),
            chaos: Input::new("1 Chaos =", key(PriceField::ChaosSellsEx)),
            items: store.items().unwrap_or_default(),
            form: None,
            search: String::new(),
            hours: Vec::new(),
            candidates: Vec::new(),
            loading: false,
            readings: Vec::new(),
            status: None,
            config,
            data_dir,
            store,
            names: ItemNames::embedded(),
            messages,
            sender,
            _hotkeys: None,
        };
        load(&app.store, CURRENCY_RATES, &mut app.divine);
        load(&app.store, CURRENCY_RATES, &mut app.chaos);
        if let Some(item) = app.items.first().cloned() {
            app.select(item);
        }
        app
    }

    fn select(&mut self, item: String) {
        let mut form = Form::new(item);
        let item = form.item.clone();
        for input in form.inputs() {
            load(&self.store, &item, input);
        }
        self.form = Some(form);
    }

    fn report<T>(&mut self, result: rusqlite::Result<T>) {
        if let Err(e) = result {
            self.status = Some(format!("Błąd zapisu w bazie: {e}"));
        }
    }

    fn refresh_items(&mut self) {
        match self.store.items() {
            Ok(items) => self.items = items,
            Err(e) => self.status = Some(format!("Błąd odczytu bazy: {e}")),
        }
    }

    fn refresh_candidates(&mut self) {
        let budget = parse_count(&self.budget_ex).unwrap_or(0);
        self.candidates = rank(&self.hours, &self.config.ranking, budget);
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        self.loading = true;
        self.status = None;
        let (config, contact) = (self.config.ranking.clone(), self.contact.clone());
        let (cache, sender, ctx) = (
            self.data_dir.join("hours"),
            self.sender.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let _ = sender.send(Message::Hours(api::load_hours(&config, &cache, &contact)));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Hours(result) => {
                    self.loading = false;
                    match result {
                        Ok(hours) => {
                            self.hours = hours;
                            self.refresh_candidates();
                        }
                        Err(message) => self.status = Some(message),
                    }
                }
                Message::Reading(Ok(reading)) => {
                    self.status = None;
                    self.readings.push(reading);
                }
                Message::Reading(Err(message)) => self.status = Some(message),
                Message::Decision(accepted) => self.decide(0, accepted),
            }
        }
    }

    /// Odczyt, którego nie da się zatwierdzić, zostaje na liście.
    fn decide(&mut self, index: usize, accepted: bool) {
        let Some(reading) = self.readings.get(index) else {
            self.status = Some("Brak odczytu do zatwierdzenia lub odrzucenia.".into());
            return;
        };
        if accepted && let Err(message) = reading.update() {
            self.status = Some(message);
            return;
        }
        self.status = None;
        let reading = self.readings.remove(index);
        if accepted {
            self.apply(&reading);
        }
    }

    fn apply(&mut self, reading: &Reading) {
        let update = match reading.update() {
            Ok(update) => update,
            Err(message) => {
                self.status = Some(message);
                return;
            }
        };
        let item = update.item.clone().unwrap_or_default();
        // Pusty zapis oznacza brak kursu, tak samo jak ręczne wyczyszczenie pola.
        let value = update.value.map(exact_text).unwrap_or_default();
        let offers = update.offers.as_ref().map(Book::to_text);
        let field = key(update.field);
        let result = self
            .store
            .save_quote(&item, field, &value)
            .and_then(|()| {
                let offers = offers.unwrap_or_default();
                self.store.save_quote(&item, &offers_key(field), &offers)
            })
            .and_then(|()| match update.item_fee {
                Some(fee) => self.store.save_quote(&item, FEE, &fee.to_string()),
                None => Ok(()),
            });
        self.report(result);
        if let Some(gold) = reading.player_gold {
            self.budget_gold = grouped(gold.into());
            let result = self.store.set_setting(BUDGET_GOLD, &self.budget_gold);
            self.report(result);
        }
        if update.item.is_some() {
            self.refresh_items();
            self.select(item);
        } else {
            load(&self.store, CURRENCY_RATES, &mut self.divine);
            load(&self.store, CURRENCY_RATES, &mut self.chaos);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (label, setting, hint) in [
                ("Budżet Ex", BUDGET_EX, "np. 3000"),
                ("Divine", BUDGET_DIVINE, "np. 10"),
                ("Chaos", BUDGET_CHAOS, "np. 200"),
                ("Budżet golda", BUDGET_GOLD, "bez limitu"),
            ] {
                let text = match setting {
                    BUDGET_EX => &mut self.budget_ex,
                    BUDGET_DIVINE => &mut self.budget_divine,
                    BUDGET_CHAOS => &mut self.budget_chaos,
                    _ => &mut self.budget_gold,
                };
                ui.label(label);
                let field = ui.add(number_field(text).hint_text(hint));
                let invalid = !text.trim().is_empty() && parse_count(text).is_none();
                let value = text.clone();
                if invalid {
                    ui.colored_label(LOSS, "tylko całe liczby");
                }
                if field.changed() && !invalid {
                    let result = self.store.set_setting(setting, value.trim());
                    self.report(result);
                    if setting == BUDGET_EX {
                        self.refresh_candidates();
                    }
                }
                ui.add_space(8.0);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let stale = self.config.app.stale_minutes;
            let mut results = Vec::new();
            for input in [&mut self.divine, &mut self.chaos] {
                let label = ui.label(input.label).id;
                results.push(edit(ui, &self.store, CURRENCY_RATES, input, true, label));
                ui.label("Ex");
                age(ui, input, stale);
                ui.add_space(8.0);
            }
            for result in results {
                self.report(result);
            }
        });
    }

    fn side_bar(&mut self, ui: &mut Ui) {
        ui.heading("Top 5 do sprawdzenia");
        ui.horizontal(|ui| {
            ui.label("Kontakt dla GGG").on_hover_text(CONTACT_HELP);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.contact)
                    .hint_text("e-mail")
                    .desired_width(150.0),
            );
            let field = field.on_hover_text(CONTACT_HELP);
            if field.lost_focus() {
                let result = self.store.set_setting(CONTACT, self.contact.trim());
                self.report(result);
            }
        });
        ui.horizontal(|ui| {
            let ready = !self.loading && !self.contact.trim().is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("Pobierz z API"))
                .clicked()
            {
                self.fetch(ui.ctx());
            }
            if self.loading {
                ui.spinner();
            }
        });
        let mut chosen = None;
        for candidate in &self.candidates {
            let name = self.names.get(&candidate.id);
            let target = currency_name(candidate.sell_for, name);
            let details = format!(
                "Kupno ok. {:.2} Ex, sprzedaż za {target} warta ok. {:.2} Ex\n\
                 Najsłabsza godzina: {:.0}%, liczba godzin: {}\n\
                 Obrót: {:.0} Ex/h, szacowany zysk: {:.0} Ex\n\
                 Bez opłat w goldzie.",
                candidate.buy_ex,
                candidate.sell_value_ex,
                candidate.worst_margin_percent,
                candidate.hours,
                candidate.volume_ex_per_hour,
                candidate.estimated_profit_ex,
            );
            ui.horizontal(|ui| {
                if ui.link(name).on_hover_text(details).clicked() {
                    chosen = Some(name.to_owned());
                }
                ui.weak(format!("> {target}, {:.0}%", candidate.margin_percent));
            });
        }
        if !self.candidates.is_empty() {
            ui.weak("Średnie z zakończonych godzin, bez golda. Cenę potwierdź w grze.");
        } else if !self.hours.is_empty() {
            ui.weak("Żaden przedmiot nie spełnia progów z config.toml.");
        }

        ui.separator();
        ui.heading("Moje przedmioty");
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Dodaj: wpisz nazwę")
                .desired_width(f32::INFINITY),
        );
        let query = self.search.trim().to_lowercase();
        if query.chars().count() >= 2 {
            for name in self
                .names
                .all()
                .into_iter()
                .filter(|n| n.to_lowercase().contains(&query))
                .take(8)
            {
                if ui.link(name).clicked() {
                    chosen = Some(name.to_owned());
                }
            }
            ui.separator();
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for item in &self.items {
                let selected = self.form.as_ref().is_some_and(|f| &f.item == item);
                if ui.selectable_label(selected, item).clicked() {
                    chosen = Some(item.clone());
                }
            }
        });
        if let Some(item) = chosen {
            self.search.clear();
            self.select(item);
        }
    }

    fn pending_readings(&mut self, ui: &mut Ui) {
        let mut decision = None;
        let ocr = &self.config.ocr;
        for (index, reading) in self.readings.iter().enumerate() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Odczyt z ekranu:");
                    ui.label(format!(
                        "chcesz {}, masz {}, kurs {}",
                        reading.want,
                        reading.have,
                        reading.ratio_text()
                    ));
                    if let Some(offers) = reading.update().ok().and_then(|u| u.offers) {
                        ui.label(format!("oferty: {}", offers_text(&offers)));
                    }
                    if let Some(fee) = reading.fee {
                        ui.label(format!("opłata {fee} golda/szt."));
                    }
                    if let Some(gold) = reading.player_gold {
                        ui.label(format!("budżet golda: {}", grouped(gold.into())));
                    }
                    // Skróty dotyczą zawsze pierwszego odczytu, więc tylko on ma je na przyciskach.
                    let label = |text: &str, hotkey: &str| match index {
                        0 => format!("{text} ({hotkey})"),
                        _ => text.to_owned(),
                    };
                    let approve = label("Zatwierdź", &ocr.approve_hotkey);
                    let reject = label("Odrzuć", &ocr.reject_hotkey);
                    let supported = reading.update().is_ok();
                    if ui
                        .add_enabled(supported, egui::Button::new(approve))
                        .clicked()
                    {
                        decision = Some((index, true));
                    }
                    if ui.button(reject).clicked() {
                        decision = Some((index, false));
                    }
                });
                for warning in reading
                    .warnings
                    .iter()
                    .cloned()
                    .chain(reading.update().err())
                {
                    ui.colored_label(WARNING, warning);
                }
            });
        }
        if let Some((index, accepted)) = decision {
            self.decide(index, accepted);
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let Some(form) = &mut self.form else {
            ui.weak("Wybierz przedmiot z listy, wyszukaj go po nazwie albo zrób odczyt z ekranu.");
            return;
        };
        let item = form.item.clone();
        let mut delete = false;
        ui.horizontal(|ui| {
            ui.heading(&item);
            delete = ui
                .small_button("Usuń dane")
                .on_hover_text("Usuwa zapisane kursy tego przedmiotu")
                .clicked();
        });
        let stale = self.config.app.stale_minutes;
        let mut results = Vec::new();
        egui::Grid::new("form")
            .num_columns(3)
            .min_col_width(110.0)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for input in form.inputs() {
                    let is_price = input.key != FEE;
                    let label = ui.label(input.label).id;
                    results.push(edit(ui, &self.store, &item, input, is_price, label));
                    if is_price {
                        ui.horizontal(|ui| {
                            age(ui, input, stale);
                            if let Some(offers) = &input.offers
                                && let Some(total) = offers.total()
                            {
                                ui.weak(format!("zapas: {}", grouped(total)))
                                    .on_hover_text(offers_text(offers));
                            }
                        });
                    }
                    ui.end_row();
                }
            });
        ui.weak("Kurs: 0,11 albo 11/100 albo 11:100. Zapis po opuszczeniu pola; Enter potwierdza, że kurs jest aktualny.");
        for result in results {
            match result {
                Ok(true) => self.refresh_items(),
                other => self.report(other),
            }
        }
        if delete {
            let result = self.store.delete_item(&item);
            self.report(result);
            self.refresh_items();
            self.select(item);
        }
    }

    fn results(&self, ui: &mut Ui) {
        let Some(form) = &self.form else {
            return;
        };
        let texts = [
            &self.budget_ex,
            &self.budget_divine,
            &self.budget_chaos,
            &self.budget_gold,
        ];
        let budgets = texts.map(|text| parse_count(text));
        if texts
            .iter()
            .zip(&budgets)
            .any(|(text, budget)| !text.trim().is_empty() && budget.is_none())
        {
            ui.weak("Popraw budżet: tylko całe liczby.");
            return;
        }
        let [exalted, divine, chaos, gold] = budgets;
        if [exalted, divine, chaos].iter().all(Option::is_none) {
            ui.weak("Podaj budżet w Ex, Divine lub Chaos.");
            return;
        }
        let budget = Budget {
            exalted,
            divine,
            chaos,
            gold,
        };
        let Some(fee) = parse_count(&form.fee.text) else {
            ui.weak("Podaj opłatę w goldzie za 1 szt. przedmiotu.");
            return;
        };
        let prices = Prices {
            item_cost_ex: form.cost_ex.price(),
            item_cost_divine: form.cost_divine.price(),
            item_cost_chaos: form.cost_chaos.price(),
            item_sells_ex: form.sells_ex.price(),
            item_sells_divine: form.sells_divine.price(),
            item_sells_chaos: form.sells_chaos.price(),
            divine_sells_ex: self.divine.price(),
            chaos_sells_ex: self.chaos.price(),
        };
        let routes = evaluate(&prices, fee, &self.config.fees, budget);
        if routes.is_empty() {
            ui.weak(
                "Podaj cenę kupna w walucie, w której masz budżet, co najmniej jedną cenę sprzedaży oraz kurs Divine lub Chaos.",
            );
            return;
        }
        egui::ScrollArea::both().show(ui, |ui| {
            for (index, route) in routes.iter().enumerate() {
                route_card(ui, index, route, &form.item);
                ui.add_space(6.0);
            }
        });
    }
}

impl eframe::App for FlipperApp {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl FlipperApp {
    fn show(&mut self, ui: &mut Ui) {
        egui::Panel::top("budget").show(ui, |ui| {
            ui.add_space(6.0);
            self.top_bar(ui);
            ui.add_space(6.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            if let Some(status) = &self.status {
                ui.colored_label(WARNING, status);
            }
            ui.weak(format!(
                "{}: jeden odczyt okna giełdy, {}: zatwierdź, {}: odrzuć. This product isn't affiliated with or endorsed by Grinding Gear Games in any way.",
                self.config.ocr.hotkey,
                self.config.ocr.approve_hotkey,
                self.config.ocr.reject_hotkey
            ));
        });
        egui::Panel::left("items")
            .default_size(320.0)
            .show(ui, |ui| self.side_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            self.pending_readings(ui);
            self.editor(ui);
            ui.separator();
            self.results(ui);
        });
        // Wiek kursów ma się odświeżać, nawet gdy nic nie klikasz.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(60));
    }
}

/// Rejestruje globalne skróty. Zajęty skrót nie blokuje pozostałych; błędy trafiają do listy.
/// Jedno naciśnięcie to dokładnie jedna akcja; przytrzymanie klawisza jej nie powtarza.
fn register_hotkeys(
    config: &Config,
    names: &ItemNames,
    sender: Sender<Message>,
    ctx: egui::Context,
) -> (Option<GlobalHotKeyManager>, Vec<String>) {
    let ocr_config = config.ocr.clone();
    let manager = match GlobalHotKeyManager::new() {
        Ok(manager) => manager,
        Err(e) => return (None, vec![format!("Skróty są niedostępne: {e}")]),
    };
    let mut errors = Vec::new();
    let mut register = |text: &str| -> Option<u32> {
        let result = text
            .parse::<HotKey>()
            .map_err(|e| format!("Nieprawidłowy skrót {text} w config.toml: {e}"))
            .and_then(|hotkey| {
                manager
                    .register(hotkey)
                    .map(|()| hotkey.id())
                    .map_err(|e| format!("Skrót {text} jest niedostępny: {e}"))
            });
        result.map_err(|e| errors.push(e)).ok()
    };
    // Drugie naciśnięcie w trakcie odczytu przestawiłoby kursor w złym momencie.
    let busy = Arc::new(AtomicBool::new(false));
    let open_trades = ocr_config.read_trades;
    let read = register(&ocr_config.hotkey);
    let approve = register(&ocr_config.approve_hotkey);
    let reject = register(&ocr_config.reject_hotkey);

    let names: Vec<String> = names.all().into_iter().map(str::to_owned).collect();
    let (title, languages) = (ocr_config.window_title, ocr_config.languages);
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state() != HotKeyState::Pressed {
            return;
        }
        let id = Some(event.id());
        if id == approve || id == reject {
            let _ = sender.send(Message::Decision(id == approve));
            ctx.request_repaint();
            return;
        }
        if id != read || busy.swap(true, Ordering::AcqRel) {
            return;
        }
        // Zrzut od razu, zanim okno się zmieni; wolniejszy OCR w osobnym wątku.
        let shot = capture::foreground_window(&title);
        let (sender, ctx) = (sender.clone(), ctx.clone());
        let (languages, names) = (languages.clone(), names.clone());
        let (title, busy) = (title.clone(), Release(busy.clone()));
        std::thread::spawn(move || {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let reading = shot.and_then(|shot| {
                let reader = ocr::Reader::new(&languages)?;
                scan::read(&reader, &shot, &title, &names, open_trades)
            });
            drop(busy);
            let _ = sender.send(Message::Reading(reading));
            ctx.request_repaint();
        });
    }));
    (Some(manager), errors)
}

/// Zwalnia blokadę odczytu, także gdy wątek się wywróci.
struct Release(Arc<AtomicBool>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn load(store: &Store, item: &str, input: &mut Input) {
    input.saved = store
        .latest_quote(item, input.key)
        .ok()
        .flatten()
        .filter(|q| !q.text.is_empty());
    input.text = input
        .saved
        .as_ref()
        .map(|q| q.text.clone())
        .unwrap_or_default();
    input.offers = store
        .latest_quote(item, &offers_key(input.key))
        .ok()
        .flatten()
        .and_then(|q| Book::parse(&q.text));
}

fn number_field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(90.0)
}

/// Zwraca `true`, gdy zapisano nową wartość.
fn edit(
    ui: &mut Ui,
    store: &Store,
    item: &str,
    input: &mut Input,
    is_price: bool,
    label: egui::Id,
) -> rusqlite::Result<bool> {
    let error = match input.text.trim() {
        "" => None,
        text if is_price => parse_positive(text).err().map(|e| e.to_string()),
        text => parse_count(text)
            .is_none()
            .then(|| "podaj całą liczbę".to_owned()),
    };
    let mut field = number_field(&mut input.text);
    if error.is_some() {
        field = field.text_color(LOSS);
    }
    let response = ui.add(field).labelled_by(label);
    let left = response.lost_focus();
    let confirmed = left && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let changed = input.text.trim() != input.saved.as_ref().map_or("", |q| q.text.as_str());
    let valid = error.is_none();
    if let Some(error) = error {
        response.on_hover_text(error);
    }
    if !left || !valid || !(changed || confirmed && input.saved.is_some()) {
        return Ok(false);
    }
    store.save_quote(item, input.key, input.text.trim())?;
    if changed && input.offers.is_some() {
        store.save_quote(item, &offers_key(input.key), "")?;
    }
    load(store, item, input);
    Ok(true)
}

fn age(ui: &mut Ui, input: &Input, stale_minutes: i64) {
    let Some(saved) = &input.saved else {
        ui.label("");
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    if (now - saved.read_at) / 60 >= stale_minutes {
        ui.colored_label(WARNING, format!("stary kurs, {}", saved.read_at_local));
    } else {
        ui.weak(&saved.read_at_local);
    }
}

/// Np. „1 po 48, 2 po 49”.
fn offers_text(offers: &Book) -> String {
    let level = |l: &poe2_flipper::book::Level| match l.stock {
        Some(stock) => format!("{} po {}", grouped(stock), exact_text(l.rate)),
        None => format!("po {}", exact_text(l.rate)),
    };
    offers
        .levels()
        .iter()
        .map(level)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Z ilu ofert składa się krok; przy jednej nie ma czego rozbijać.
fn fills_text(step: &Step) -> String {
    if step.fills.len() < 2 {
        return String::new();
    }
    let price = |rate: Fraction| match step.receive_currency {
        Currency::Item => rate.recip(),
        _ => rate,
    };
    step.fills
        .iter()
        .map(|f| format!("{} po {}", grouped(f.receive), exact_text(price(f.rate))))
        .collect::<Vec<_>>()
        .join(", ")
}

fn currency_name(currency: Currency, item: &str) -> &str {
    match currency {
        Currency::Exalted => "Ex",
        Currency::Chaos => "Chaos",
        Currency::Divine => "Divine",
        Currency::Item => item,
    }
}

fn route_card(ui: &mut Ui, index: usize, route: &RouteResult, item: &str) {
    let path: Vec<&str> = route
        .path()
        .into_iter()
        .map(|c| currency_name(c, item))
        .collect();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(format!("{}. {}", index + 1, path.join(" > ")));
            if !route.realized {
                ui.weak("bez powrotu na Ex, zysk niezrealizowany (wycena)");
            }
        });
        if route.is_empty() {
            ui.weak("Budżet nie wystarcza nawet na jedną całą sztukę.");
            return;
        }
        let color = if route.is_loss() { LOSS } else { GAIN };
        let percent = route
            .profit_percent()
            .map_or_else(String::new, |p| format!(" ({}%)", signed(p, 2)));
        let label = if route.is_loss() { "STRATA" } else { "Zysk" };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "{label}: {} Ex{percent}",
                    signed(route.profit_ex(), 2)
                ))
                .color(color)
                .strong(),
            );
            ui.separator();
            let efficiency = route.profit_per_100k_gold().map_or_else(
                || "brak opłat".to_owned(),
                |p| format!("{} Ex", signed(p, 2)),
            );
            ui.label(format!("na 100 tys. golda: {efficiency}"));
            ui.separator();
            ui.label(format!("gold razem: {}", grouped(route.gold)));
            ui.separator();
            ui.label(format!(
                "niewydane: {} {}",
                grouped(route.unspent),
                currency_name(route.start, item)
            ));
            if route.limited_by_offers {
                ui.separator();
                ui.colored_label(WARNING, "limit ofert").on_hover_text(
                    "Znane oferty się kończą albo dalsze są już nieopłacalne, więc większy budżet nic nie da.",
                );
            }
        });
        egui::Grid::new(("steps", index))
            .spacing([18.0, 3.0])
            .show(ui, |ui| {
                for (number, step) in route.steps.iter().enumerate() {
                    ui.label(format!("Krok {}", number + 1));
                    ui.label(format!(
                        "oddajesz {} {}",
                        grouped(step.pay),
                        currency_name(step.pay_currency, item)
                    ));
                    ui.label(format!(
                        "dostajesz {} {}",
                        grouped(step.receive),
                        currency_name(step.receive_currency, item)
                    ));
                    ui.label(format!("{} golda", grouped(step.gold)));
                    ui.weak(fills_text(step));
                    ui.end_row();
                }
            });
    });
}

fn signed(value: Fraction, decimals: u32) -> String {
    let text = format_fraction(value, decimals);
    if value > Fraction::from_integer(0) {
        format!("+{text}")
    } else {
        text
    }
}

fn grouped(value: i128) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(' ');
        }
        result.push(digit);
    }
    result
}

pub struct StartupError(pub String);

impl eframe::App for StartupError {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Nie mogę uruchomić programu");
            ui.colored_label(LOSS, &self.0);
        });
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::{Harness, kittest::Queryable};
    use poe2_flipper::reading::RawReading;

    use super::*;

    fn harness(prepare: impl FnOnce(&Store)) -> Harness<'static, FlipperApp> {
        let config = Config::parse(include_str!("../config.toml")).unwrap();
        let store = Store::in_memory().unwrap();
        prepare(&store);
        let app = FlipperApp::with_store(config, PathBuf::new(), store);
        let mut harness = Harness::builder()
            .with_size([1280.0, 1000.0])
            .build_ui_state(
                |ui, app: &mut FlipperApp| {
                    app.receive();
                    app.show(ui);
                },
                app,
            );
        harness.run();
        harness
    }

    fn control_case(store: &Store) {
        store.set_setting(BUDGET_EX, "3000").unwrap();
        store.save_quote("", "divine_sells_ex", "300").unwrap();
        for (field, value) in [("cost_ex", "30"), ("sells_divine", "0,11"), (FEE, "200")] {
            store.save_quote("Regal Orb", field, value).unwrap();
        }
    }

    fn reading(want: &str, have: &str, ratio: (i128, i128)) -> Reading {
        let names = ItemNames::embedded();
        RawReading {
            want_names: vec![want.into()],
            have_names: vec![have.into()],
            order_ratio: Some(Fraction::new(ratio.0, ratio.1)),
            market_ratio: Some(Fraction::new(ratio.0, ratio.1)),
            want_count: Some(100),
            gold: Some(20_000),
            ..RawReading::default()
        }
        .interpret(&names.all())
        .unwrap()
    }

    #[test]
    fn shows_control_case_from_saved_data() {
        let harness = harness(control_case);
        harness.get_by_label("1. Ex > Regal Orb > Divine");
        harness.get_by_label("2. Ex > Regal Orb > Divine > Ex");
        harness.get_by_label("na 100 tys. golda: +70,62 Ex");
        harness.get_by_label("gold razem: 424 800");
    }

    /// Górny pasek nie może się nakładać, także w najmniejszym oknie i ze starymi kursami.
    #[test]
    fn top_bar_widgets_do_not_overlap() {
        for width in [818.0, 1000.0, 1161.0, 1600.0] {
            for filled in [false, true] {
                let mut harness = harness(|store| {
                    if filled {
                        control_case(store);
                        store.save_quote("", "chaos_sells_ex", "16,03").unwrap();
                        store.set_setting(BUDGET_GOLD, "445 752").unwrap();
                    }
                });
                if filled {
                    harness.state_mut().divine.saved.as_mut().unwrap().read_at = 0;
                    harness.state_mut().chaos.saved.as_mut().unwrap().read_at = 0;
                }
                harness.set_size(egui::vec2(width, 780.0));
                harness.run();
                let mut rects = Vec::new();
                for label in [
                    "Budżet Ex",
                    "Divine",
                    "Chaos",
                    "Budżet golda",
                    "1 Divine =",
                    "1 Chaos =",
                ] {
                    rects.extend(harness.query_all_by_label(label).map(|n| (label, n.rect())));
                }
                rects.extend(
                    harness
                        .query_all_by_role(egui::accesskit::Role::TextInput)
                        .map(|n| ("pole", n.rect())),
                );
                for (i, (name, a)) in rects.iter().enumerate() {
                    assert!(a.right() <= width, "{name} wychodzi poza okno {width}");
                    for (other, b) in &rects[i + 1..] {
                        let overlap = a.intersect(*b);
                        assert!(
                            a == b || overlap.width() < 1.0 || overlap.height() < 1.0,
                            "{name} nachodzi na {other} przy szerokości {width}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn typing_a_price_saves_it_and_updates_routes() {
        let mut harness = harness(control_case);
        let label = "Sprzedaż: ile Ex za 1 szt.";
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, label)
            .type_text("33");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        let saved = harness
            .state()
            .store
            .latest_quote("Regal Orb", "sells_ex")
            .unwrap()
            .unwrap();
        assert_eq!(saved.text, "33");
        harness.get_by_label("2. Ex > Regal Orb > Ex");
    }

    #[test]
    fn reading_changes_data_only_after_approval() {
        let mut harness = harness(control_case);
        let send = |harness: &Harness<'_, FlipperApp>, r| {
            harness
                .state()
                .sender
                .send(Message::Reading(Ok(r)))
                .unwrap();
        };
        send(&harness, reading("Orb of Alchemy", "Exalted Orb", (1, 4)));
        harness.run();
        assert_eq!(harness.state().items, ["Regal Orb"]);
        harness.get_by_label("Zatwierdź (F10)").click();
        harness.run();
        let form = harness.state().form.as_ref().unwrap();
        assert_eq!(form.item, "Orb of Alchemy");
        assert_eq!(
            (form.cost_ex.text.as_str(), form.fee.text.as_str()),
            ("4", "200")
        );

        send(&harness, reading("Exalted Orb", "Divine Orb", (372, 1)));
        harness.run();
        harness.get_by_label("Odrzuć (F8)").click();
        harness.run();
        assert_eq!(harness.state().divine.text, "300");
        assert!(harness.state().readings.is_empty());
    }

    #[test]
    fn approving_no_stock_clears_the_old_price() {
        let mut harness = harness(control_case);
        let mut no_stock = reading("Divine Orb", "Regal Orb", (1, 1));
        no_stock.ratio = None;
        for message in [Message::Reading(Ok(no_stock)), Message::Decision(true)] {
            harness.state().sender.send(message).unwrap();
        }
        harness.run();
        let form = harness.state().form.as_ref().unwrap();
        assert_eq!(form.sells_divine.text, "");
        assert_eq!(form.cost_ex.text, "30");
        assert!(
            harness
                .query_by_label("1. Ex > Regal Orb > Divine")
                .is_none()
        );
    }

    #[test]
    fn player_gold_becomes_budget_only_after_approval() {
        let mut harness = harness(control_case);
        let mut reading = reading("Orb of Alchemy", "Exalted Orb", (1, 4));
        reading.player_gold = Some(46_627);
        for (accepted, budget) in [(false, ""), (true, "46 627")] {
            let sender = harness.state().sender.clone();
            sender.send(Message::Reading(Ok(reading.clone()))).unwrap();
            harness.run();
            harness.get_by_label("budżet golda: 46 627");
            sender.send(Message::Decision(accepted)).unwrap();
            harness.run();
            assert_eq!(harness.state().budget_gold, budget);
        }
        assert_eq!(parse_count(&harness.state().budget_gold), Some(46_627));
        let saved = harness.state().store.setting(BUDGET_GOLD).unwrap();
        assert_eq!(saved.as_deref(), Some("46 627"));
    }

    #[test]
    fn approved_chaos_purchase_starts_a_route_from_chaos() {
        let mut harness = harness(|store| {
            store.set_setting(BUDGET_CHAOS, "200").unwrap();
            store.save_quote("", "chaos_sells_ex", "16").unwrap();
            store.save_quote("Regal Orb", "sells_ex", "40").unwrap();
        });
        let bought = reading("Regal Orb", "Chaos Orb", (1, 2));
        for message in [Message::Reading(Ok(bought)), Message::Decision(true)] {
            harness.state().sender.send(message).unwrap();
        }
        harness.run();
        assert_eq!(harness.state().form.as_ref().unwrap().cost_chaos.text, "2");
        harness.get_by_label("1. Chaos > Regal Orb > Ex");
        // 200 Chaos to 3200 Ex, a 100 szt. po 40 Ex to 4000 Ex.
        harness.get_by_label("Zysk: +800,00 Ex (+25,00%)");
        harness.get_by_label("niewydane: 0 Chaos");
    }

    #[test]
    fn approved_offers_limit_the_route_until_price_is_edited() {
        let mut harness = harness(|store| {
            store.set_setting(BUDGET_EX, "3000").unwrap();
            store.save_quote("Regal Orb", "sells_ex", "60").unwrap();
        });
        let mut bought = reading("Regal Orb", "Exalted Orb", (1, 48));
        bought.offers = Book::parse("1@48; 2@49; 34@50").map(|b| b.recip());
        let sender = harness.state().sender.clone();
        sender.send(Message::Reading(Ok(bought))).unwrap();
        harness.run();
        harness.get_by_label("oferty: 1 po 48, 2 po 49, 34 po 50");
        sender.send(Message::Decision(true)).unwrap();
        harness.run();
        harness.get_by_label("zapas: 37");
        harness.get_by_label("1 po 48, 2 po 49, 34 po 50");
        harness.get_by_label("limit ofert");
        // 37 * 60 - (48 + 98 + 1700)
        harness.get_by_label("Zysk: +374,00 Ex (+20,26%)");

        let field = "Kupno: ile Ex za 1 szt.";
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, field)
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, field)
            .type_text("0");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.query_by_label("zapas: 37").is_none());
        assert!(harness.query_by_label("limit ofert").is_none());
    }

    #[test]
    fn hotkeys_decide_about_the_oldest_reading() {
        let mut harness = harness(control_case);
        let send = |harness: &mut Harness<'_, FlipperApp>, message| {
            harness.state().sender.send(message).unwrap();
            harness.run();
        };
        let alchemy = reading("Orb of Alchemy", "Exalted Orb", (1, 4));
        let divine = reading("Exalted Orb", "Divine Orb", (372, 1));
        send(&mut harness, Message::Reading(Ok(alchemy)));
        send(&mut harness, Message::Reading(Ok(divine.clone())));
        harness.get_by_label("Zatwierdź (F10)");
        harness.get_by_label("Zatwierdź");

        send(&mut harness, Message::Decision(true));
        assert_eq!(
            harness.state().form.as_ref().unwrap().item,
            "Orb of Alchemy"
        );
        assert_eq!(harness.state().readings, [divine]);

        send(&mut harness, Message::Decision(false));
        assert!(harness.state().readings.is_empty());
        assert_eq!(harness.state().divine.text, "300");

        send(&mut harness, Message::Decision(true));
        harness.get_by_label("Brak odczytu do zatwierdzenia lub odrzucenia.");
    }

    #[test]
    fn approve_hotkey_keeps_unsupported_reading() {
        let mut harness = harness(control_case);
        let unsupported = reading("Orb of Alchemy", "Regal Orb", (1, 4));
        let message = unsupported.update().unwrap_err();
        for sent in [Message::Reading(Ok(unsupported)), Message::Decision(true)] {
            harness.state().sender.send(sent).unwrap();
        }
        harness.run();
        assert_eq!(harness.state().readings.len(), 1);
        assert_eq!(harness.state().status, Some(message));
    }

    #[test]
    fn clicking_a_candidate_opens_it() {
        let mut harness = harness(control_case);
        harness.state_mut().candidates = vec![Candidate {
            id: "Metadata/Items/Currency/CurrencyModValues".into(),
            sell_for: Currency::Divine,
            buy_ex: 1.0,
            sell_value_ex: 1.5,
            margin_percent: 50.0,
            worst_margin_percent: 40.0,
            volume_ex_per_hour: 9000.0,
            hours: 6,
            estimated_profit_ex: 450.0,
        }];
        harness.run();
        harness.get_by_label("Divine Orb").click();
        harness.run();
        assert_eq!(harness.state().form.as_ref().unwrap().item, "Divine Orb");
    }

    #[test]
    fn errors_from_background_work_are_visible() {
        let mut harness = harness(|_| {});
        harness
            .state()
            .sender
            .send(Message::Hours(Err("Błąd testowy".into())))
            .unwrap();
        harness.run();
        harness.get_by_label("Błąd testowy");
        assert!(!harness.state().loading);
    }
}
