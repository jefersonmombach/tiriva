use tiriva_kit::{buttons, text, App, Event, Widget};

struct Counter(i32);

impl App for Counter {
    fn title(&self) -> String {
        "Counter".into()
    }
    fn view(&self) -> Vec<Widget> {
        vec![text(format!("Total: {}", self.0)), buttons(&[("add", "Add 1")])]
    }
    fn update(&mut self, ev: Event) {
        if ev == (Event::Button { id: "add".into() }) {
            self.0 += 1;
        }
    }
}

fn main() {
    tiriva_kit::run(Counter(0));
}
