//! Which widget receives a click inside a `children_with_response` container.
use cpui::App;
use cpui_test::{Harness, Role, Setup};

#[derive(Default, Debug)]
struct T {
    card: usize,
    icon: usize,
    button: usize,
}

impl App for T {
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        let (_, card) = ui.container(cpui::Style::default().w(200.0).h(40.0)).children_with_response(|ui| {
            // The icon inside its own response container: the inner container claims the click.
            let (_, icon) = ui.container(cpui::Style::default()).children_with_response(|ui| {
                ui.icon(cpui::IconName::Close).aria_label("the icon").aria_role(cpui::accesskit::Role::Button).tab_stop(true);
            });
            if icon.clicked() {
                self.icon += 1;
            }
            let icon: cpui::IconName = cpui::IconName::Close;
            if ui.button("").icon_only().icon(icon).primary().tooltip("the button".to_owned()).aria_label("the button".to_owned()).clicked() {
                self.button += 1;
            }
        });
        if card.clicked() {
            self.card += 1;
        }
    }
}

#[test]
fn nested_icon_vs_button_receive_clicks() {
    let mut h: Harness<T> = Harness::with(Setup::new().size(400, 200), T::default());
    h.frame();
    let icon = h.get(Role::Button, "the icon").center();
    let button = h.get(Role::Button, "the button").center();
    eprintln!("icon at {icon:?} button at {button:?}");
    h.click_at(icon);
    eprintln!("after icon click: {:?}", h.app);
    h.click_at(button);
    eprintln!("after button click: {:?}", h.app);
}
