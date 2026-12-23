/// Pure, testable label layout rules for a treemap box.
///
/// Boxes are sized by memory share, so the least greedy processes end up with
/// very little room. Instead of squeezing every field into whatever is left,
/// each box is filled strictly by priority and the next level is only added
/// once the higher ones fit:
///   1. icon -> 2. instance badge -> 3. name -> 4. share -> 5. size.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LabelPlan {
    pub show_icon: bool,
    pub show_badge: bool,
    pub show_name: bool,
    pub show_share: bool,
    pub show_size: bool,
}

/// Already-scaled measurements taken by the painter for one box.
#[derive(Clone, Copy, Debug)]
pub struct LabelInput {
    pub width: i32,
    pub height: i32,
    pub icon_size: i32,
    pub min_icon_size: i32,
    pub min_width: i32,
    pub min_height: i32,
    pub icon_gap: i32,
    pub has_icon: bool,
    pub has_badge: bool,
    pub badge_width: i32,
    pub badge_gap: i32,
    pub name_width: i32,
    pub row_gap: i32,
    pub share_row_height: i32,
    pub size_row_height: i32,
    pub share_width: i32,
    pub size_width: i32,
}

pub fn plan_labels(input: &LabelInput) -> LabelPlan {
    if input.width < input.min_width
        || input.height < input.min_height
        || input.icon_size < input.min_icon_size
    {
        return LabelPlan::default();
    }

    let used_by_icon = if input.has_icon {
        input.icon_size + input.icon_gap
    } else {
        0
    };

    let show_badge =
        input.has_badge && input.width >= used_by_icon + input.badge_width + input.badge_gap;
    let name_right = input.width
        - if show_badge {
            input.badge_width + input.badge_gap
        } else {
            0
        };
    // A truncated "chrome..." tells the user nothing inside a sliver of a box,
    // so the name is shown whole or not at all.
    let show_name = input.name_width <= name_right - used_by_icon;

    let details_top = input.icon_size + input.row_gap;
    let show_share =
        details_top + input.share_row_height <= input.height && input.share_width <= input.width;
    // The share ranks above the byte count, so a box tall enough for exactly
    // one extra row keeps the share instead of the size.
    let show_size = show_share
        && details_top + input.share_row_height + input.size_row_height <= input.height
        && input.size_width <= input.width;

    LabelPlan {
        show_icon: input.has_icon,
        show_badge,
        show_name,
        show_share,
        show_size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> LabelInput {
        LabelInput {
            width: 160,
            height: 90,
            icon_size: 14,
            min_icon_size: 9,
            min_width: 4,
            min_height: 6,
            icon_gap: 4,
            has_icon: true,
            has_badge: true,
            badge_width: 22,
            badge_gap: 2,
            name_width: 40,
            row_gap: 2,
            share_row_height: 15,
            size_row_height: 16,
            share_width: 30,
            size_width: 50,
        }
    }

    #[test]
    fn roomy_box_shows_everything() {
        let plan = plan_labels(&base());
        assert_eq!(
            plan,
            LabelPlan {
                show_icon: true,
                show_badge: true,
                show_name: true,
                show_share: true,
                show_size: true,
            }
        );
    }

    #[test]
    fn box_below_minimum_inner_size_shows_nothing() {
        let input = LabelInput { width: 3, ..base() };
        assert_eq!(plan_labels(&input), LabelPlan::default());

        let input = LabelInput {
            height: 5,
            ..base()
        };
        assert_eq!(plan_labels(&input), LabelPlan::default());
    }

    #[test]
    fn icon_below_legible_size_disables_all_labels() {
        let input = LabelInput {
            width: 10,
            height: 10,
            icon_size: 8,
            ..base()
        };
        assert_eq!(plan_labels(&input), LabelPlan::default());
    }

    #[test]
    fn missing_icon_returns_its_space_to_the_name() {
        let with_icon = LabelInput {
            width: 70,
            name_width: 40,
            ..base()
        };
        // 70 - badge(24) - icon(14 + 4) = 28 < 40
        let plan = plan_labels(&with_icon);
        assert!(plan.show_icon);
        assert!(!plan.show_name);

        let without_icon = LabelInput {
            has_icon: false,
            ..with_icon
        };
        let plan = plan_labels(&without_icon);
        assert!(!plan.show_icon);
        assert!(plan.show_name); // 70 - badge(24) = 46 >= 40
    }

    #[test]
    fn badge_is_dropped_when_the_row_is_too_narrow() {
        let input = LabelInput {
            width: 42, // icon(14 + 4) + badge(22) + gap(2) = 42 fits exactly
            name_width: 10,
            ..base()
        };
        let plan = plan_labels(&input);
        assert!(plan.show_badge);
        assert!(!plan.show_name); // 42 - 24 - 18 = 0 < 10

        let narrower = LabelInput { width: 41, ..input };
        let plan = plan_labels(&narrower);
        assert!(!plan.show_badge);
        assert!(plan.show_name); // 41 - 18 = 23 >= 10
    }

    #[test]
    fn share_beats_size_when_only_one_extra_row_fits() {
        // details_top = 14 + 2 = 16; one row needs 16 + 15 = 31; two rows 47.
        let one_row = LabelInput {
            height: 31,
            ..base()
        };
        let plan = plan_labels(&one_row);
        assert!(plan.show_share);
        assert!(!plan.show_size);

        let two_rows = LabelInput {
            height: 47,
            ..base()
        };
        let plan = plan_labels(&two_rows);
        assert!(plan.show_share);
        assert!(plan.show_size);

        let no_rows = LabelInput {
            height: 30,
            ..base()
        };
        let plan = plan_labels(&no_rows);
        assert!(!plan.show_share);
        assert!(!plan.show_size);
    }

    #[test]
    fn wide_text_that_does_not_fit_the_box_is_hidden() {
        let input = LabelInput {
            share_width: 200,
            size_width: 200,
            ..base()
        };
        let plan = plan_labels(&input);
        assert!(!plan.show_share);
        assert!(!plan.show_size);

        let narrow_size = LabelInput {
            size_width: 161,
            ..base()
        };
        let plan = plan_labels(&narrow_size);
        assert!(plan.show_share);
        assert!(!plan.show_size);
    }

    #[test]
    fn lone_instance_has_no_badge_and_name_gets_full_width() {
        let input = LabelInput {
            has_badge: false,
            width: 60,
            name_width: 42,
            ..base()
        };
        let plan = plan_labels(&input);
        assert!(!plan.show_badge);
        assert!(plan.show_name); // 60 - 18 = 42 >= 42
    }
}
