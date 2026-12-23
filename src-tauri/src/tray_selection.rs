pub(crate) type RegisteredProduct = (&'static str, &'static str);
const PRODUCT_PREFIX: &str = "ait-toolbox.tray.product.";

pub(crate) fn product_menu_id(product_id: &str) -> String {
    format!("{PRODUCT_PREFIX}{product_id}")
}

/// The tray and the renderer exchange only an enrolled product ID.
#[derive(Default)]
pub(crate) struct TraySelection {
    products: Vec<RegisteredProduct>,
    pending: Option<&'static str>,
}

impl TraySelection {
    pub(crate) fn products(&self) -> &[RegisteredProduct] {
        &self.products
    }

    pub(crate) fn replace_products(&mut self, products: Vec<RegisteredProduct>) {
        if self
            .pending
            .is_some_and(|pending| !products.iter().any(|(id, _)| *id == pending))
        {
            self.pending = None;
        }
        self.products = products;
    }

    pub(crate) fn queue_menu_selection(&mut self, menu_id: &str) -> bool {
        let Some(candidate) = menu_id.strip_prefix(PRODUCT_PREFIX) else {
            return false;
        };
        let Some(&(id, _)) = self.products.iter().find(|(id, _)| *id == candidate) else {
            return false;
        };
        self.pending = Some(id);
        true
    }

    pub(crate) fn take(&mut self) -> Option<&'static str> {
        self.pending.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROL: RegisteredProduct = ("ait-pulse-control", "AIT Pulse");
    const BOARD: RegisteredProduct = ("ait-pulse-board", "AIT Pulse Board");

    #[test]
    fn only_registered_menu_ids_can_select_and_selection_is_consumed() {
        let mut state = TraySelection::default();
        let control = product_menu_id(CONTROL.0);
        assert!(!state.queue_menu_selection(&control));
        state.replace_products(vec![CONTROL]);
        assert_eq!(state.products(), &[CONTROL]);
        assert!(!state.queue_menu_selection("ait-pulse-control"));
        assert!(!state.queue_menu_selection("ait-toolbox.tray.exit"));
        assert!(!state.queue_menu_selection(&product_menu_id(BOARD.0)));
        assert!(!state.queue_menu_selection(&product_menu_id(r"C:\private\AIT-Pulse.exe")));
        assert!(state.queue_menu_selection(&control));
        assert_eq!(state.take(), Some(CONTROL.0));
        assert_eq!(state.take(), None);
    }

    #[test]
    fn forgetting_a_product_discards_stale_menu_and_pending_selection() {
        let mut state = TraySelection::default();
        let control = product_menu_id(CONTROL.0);
        state.replace_products(vec![CONTROL, BOARD]);
        assert!(state.queue_menu_selection(&control));
        state.replace_products(vec![BOARD]);
        assert_eq!(state.take(), None);
        assert!(!state.queue_menu_selection(&control));
        state.replace_products(vec![CONTROL, BOARD]);
        assert_eq!(state.take(), None);
    }

    #[test]
    fn latest_native_click_wins_with_only_one_pending_id() {
        let mut state = TraySelection::default();
        let control = product_menu_id(CONTROL.0);
        let board = product_menu_id(BOARD.0);
        assert_ne!(control, board);
        state.replace_products(vec![CONTROL, BOARD]);
        assert!(state.queue_menu_selection(&control));
        assert!(state.queue_menu_selection(&board));
        state.replace_products(vec![BOARD]);
        assert_eq!(state.take(), Some(BOARD.0));
        assert_eq!(state.take(), None);
    }
}
