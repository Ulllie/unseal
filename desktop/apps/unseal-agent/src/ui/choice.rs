//! What the choice of the way to unlock says and offers. No drawing here.
use unseal_core::{ApproverKind, PhoneKind, Storage};
use unseal_platform::{words, BiometricState};

/// What the user decided.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Choice {
    Close,
    Biometrics,
    PairedPhone,
    PairPhone,
}

/// Can the biometrics of this computer be chosen?
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Sensor {
    Found(BiometricState),
    /// Not made for this system yet: the card is shown, but cannot be chosen.
    InDevelopment,
}

impl Sensor {
    pub(super) fn read(storage: &Storage) -> Self {
        storage.bio.as_ref().map_or(Sensor::InDevelopment, |b| Sensor::Found(b.state()))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChoiceView {
    pub(super) selected: ApproverKind,
    pub(super) current: Option<ApproverKind>,
    /// The paired phone, if there is one.
    pub(super) phone: Option<PhoneKind>,
    pub(super) sensor: Sensor,
}

impl ChoiceView {
    pub(super) fn new(storage: &Storage) -> Self {
        Self::of(storage.method(), storage.load_pairing().ok().flatten().map(|p| p.kind), Sensor::read(storage))
    }

    fn of(current: Option<ApproverKind>, phone: Option<PhoneKind>, sensor: Sensor) -> Self {
        let best = if sensor == Sensor::Found(BiometricState::Ready) { ApproverKind::LocalBiometric } else { ApproverKind::Phone };
        let mut v = Self { selected: ApproverKind::Phone, current, phone, sensor };
        v.select(current.unwrap_or(best));
        v
    }

    pub(super) fn select(&mut self, method: ApproverKind) {
        if method == ApproverKind::Phone || self.can_select_biometrics() {
            self.selected = method;
        }
    }

    pub(super) fn can_select_biometrics(&self) -> bool {
        self.sensor != Sensor::InDevelopment
    }

    fn noun(&self) -> &'static str {
        match self.phone {
            Some(k) if k != PhoneKind::Other => k.noun(),
            _ => "phone",
        }
    }

    pub(super) fn close_label(&self) -> &'static str {
        if self.current.is_none() { "Later" } else { "Cancel" }
    }

    /// Label, meaning and whether it can be pressed.
    pub(super) fn primary(&self) -> (String, Choice, bool) {
        let in_use = self.current == Some(self.selected);
        match self.selected {
            ApproverKind::LocalBiometric if in_use => ("Done".into(), Choice::Close, true),
            ApproverKind::LocalBiometric => (format!("Use {}", words::BIOMETRICS), Choice::Biometrics, self.sensor == Sensor::Found(BiometricState::Ready)),
            ApproverKind::Phone if in_use => ("Pair another phone".into(), Choice::PairPhone, true),
            ApproverKind::Phone => (format!("Use {}", self.noun()), if self.phone.is_some() { Choice::PairedPhone } else { Choice::PairPhone }, true),
        }
    }

    pub(super) fn note(&self) -> String {
        match (self.selected, self.sensor) {
            (ApproverKind::Phone, _) if self.current == Some(ApproverKind::Phone) => "Pairing another phone disconnects the current one.".into(),
            (ApproverKind::Phone, _) => format!("You need Unseal on your phone, on the same Wi\u{2011}Fi as this {}.", words::COMPUTER),
            (_, Sensor::Found(BiometricState::Ready)) => "Nothing else is needed. You can switch to your phone later in the Unseal menu.".into(),
            (_, Sensor::Found(BiometricState::NoSensor)) => words::NO_SENSOR.into(),
            (_, Sensor::Found(BiometricState::NotEnrolled)) => words::NOT_ENROLLED.into(),
            (_, _) => words::SENSOR_UNAVAILABLE.into(),
        }
    }

    fn badge(&self, method: ApproverKind) -> &'static str {
        if self.current == Some(method) { "In use" } else { "" }
    }

    /// Title, detail and badge of the phone's card.
    pub(super) fn phone_card(&self) -> (String, String, &'static str) {
        let title = if self.phone.is_some() { self.noun() } else { "Phone" };
        let biometrics = self.phone.map_or("biometrics", |k| k.biometrics());
        (super::screen::capitalized(title), format!("Swipe and {}", biometrics.trim_start_matches("a ")), self.badge(ApproverKind::Phone))
    }

    pub(super) fn biometrics_card(&self) -> (String, String, &'static str) {
        let detail = if self.can_select_biometrics() { words::BIOMETRICS_USE } else { "In development" };
        (words::BIOMETRICS.into(), detail.into(), self.badge(ApproverKind::LocalBiometric))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: Sensor = Sensor::Found(BiometricState::Ready);

    #[test]
    fn the_first_choice() {
        let v = ChoiceView::of(None, None, READY);
        assert_eq!((v.selected, v.primary().1, v.close_label()), (ApproverKind::LocalBiometric, Choice::Biometrics, "Later"));
        let v = ChoiceView::of(None, None, Sensor::Found(BiometricState::NoSensor));
        assert_eq!((v.selected, v.primary().1), (ApproverKind::Phone, Choice::PairPhone));
    }

    #[test]
    fn a_sensor_that_is_not_ready_cannot_be_used() {
        let mut v = ChoiceView::of(None, None, Sensor::Found(BiometricState::NotEnrolled));
        v.select(ApproverKind::LocalBiometric);
        assert!(!v.primary().2);
        assert_eq!(v.note(), words::NOT_ENROLLED);
    }

    #[test]
    fn biometrics_in_development_are_never_selected() {
        let mut v = ChoiceView::of(None, None, Sensor::InDevelopment);
        v.select(ApproverKind::LocalBiometric);
        assert_eq!((v.selected, v.primary().1, v.primary().2), (ApproverKind::Phone, Choice::PairPhone, true));
        assert_eq!(v.biometrics_card().1, "In development");
    }

    #[test]
    fn changing_back_to_the_paired_phone() {
        let mut v = ChoiceView::of(Some(ApproverKind::LocalBiometric), Some(PhoneKind::Iphone), READY);
        assert_eq!((v.primary().1, v.close_label()), (Choice::Close, "Cancel"));
        v.select(ApproverKind::Phone);
        assert_eq!((v.primary().0.as_str(), v.primary().1), ("Use iPhone", Choice::PairedPhone));
    }
}
