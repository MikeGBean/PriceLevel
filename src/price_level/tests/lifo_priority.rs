//! LIFO time priority within a price level (`QueuePriority::Lifo`).
//!
//! The rules pinned here:
//! - the freshest resting order is matched first;
//! - an amendment that changes quantity (up or down) refreshes the order to
//!   the front; an amendment that changes nothing keeps its place;
//! - a partial fill keeps the maker's place;
//! - an iceberg replenishment is not a fresh quote and moves to the back;
//! - a snapshot restored with the same priority keeps the matching order,
//!   and later fresh orders still land in front;
//! - the default stays FIFO.

#[cfg(test)]
mod tests {
    use crate::UuidGenerator;
    use crate::execution::{MatchResult, TakerKind};
    use crate::orders::{Hash32, Id, OrderType, OrderUpdate, Side, TimeInForce};
    use crate::price_level::level::PriceLevel;
    use crate::price_level::order_queue::QueuePriority;
    use crate::price_level::snapshot::PriceLevelSnapshotPackage;
    use crate::utils::{Price, Quantity, TimestampMs};
    use uuid::Uuid;

    const PRICE: u128 = 101_125;
    const EXECUTION_MS: u64 = 1_700_000_000_000;

    fn standard(id: u64, quantity: u64) -> OrderType<()> {
        OrderType::Standard {
            id: Id::from_u64(id),
            price: Price::new(PRICE),
            quantity: Quantity::new(quantity),
            side: Side::Sell,
            user_id: Hash32::zero(),
            timestamp: TimestampMs::new(id),
            time_in_force: TimeInForce::Gtc,
            extra_fields: (),
        }
    }

    fn iceberg(id: u64, visible: u64, hidden: u64) -> OrderType<()> {
        OrderType::IcebergOrder {
            id: Id::from_u64(id),
            price: Price::new(PRICE),
            visible_quantity: Quantity::new(visible),
            hidden_quantity: Quantity::new(hidden),
            side: Side::Sell,
            user_id: Hash32::zero(),
            timestamp: TimestampMs::new(id),
            time_in_force: TimeInForce::Gtc,
            extra_fields: (),
        }
    }

    fn lifo_level() -> PriceLevel {
        PriceLevel::with_priority(PRICE, QueuePriority::Lifo)
    }

    fn take(level: &PriceLevel, quantity: u64, taker: u64) -> MatchResult {
        level.match_order(
            quantity,
            Id::from_u64(taker),
            TimeInForce::Gtc,
            TakerKind::Standard,
            TimestampMs::new(EXECUTION_MS),
            &UuidGenerator::new(Uuid::nil()),
        )
    }

    fn maker_ids(result: &MatchResult) -> Vec<Id> {
        result
            .trades()
            .as_vec()
            .iter()
            .map(|t| t.maker_order_id())
            .collect()
    }

    fn queue_ids(level: &PriceLevel) -> Vec<Id> {
        level
            .snapshot_by_insertion_seq()
            .expect("materialize")
            .iter()
            .map(|o| o.id())
            .collect()
    }

    fn ids(raw: &[u64]) -> Vec<Id> {
        raw.iter().map(|&i| Id::from_u64(i)).collect()
    }

    fn set_quantity(level: &PriceLevel, id: u64, quantity: u64) {
        level
            .update_order(OrderUpdate::UpdateQuantity {
                order_id: Id::from_u64(id),
                new_quantity: Quantity::new(quantity),
            })
            .expect("update accepted");
    }

    #[test]
    fn test_default_priority_is_fifo() {
        assert_eq!(PriceLevel::new(PRICE).priority(), QueuePriority::Fifo);
        assert_eq!(QueuePriority::default(), QueuePriority::Fifo);
        assert_eq!(lifo_level().priority(), QueuePriority::Lifo);
    }

    #[test]
    fn test_lifo_matches_freshest_first() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        assert_eq!(queue_ids(&level), ids(&[3, 2, 1]));

        let result = take(&level, 25, 100);
        assert!(result.is_complete());
        assert_eq!(maker_ids(&result), ids(&[3, 2, 1]));
        assert_eq!(level.visible_quantity(), 5);
        assert_eq!(queue_ids(&level), ids(&[1]));
    }

    #[test]
    fn test_fifo_still_matches_oldest_first() {
        let level = PriceLevel::new(PRICE);
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        let result = take(&level, 25, 100);
        assert_eq!(maker_ids(&result), ids(&[1, 2, 3]));
    }

    #[test]
    fn test_lifo_partial_fill_keeps_place() {
        let level = lifo_level();
        level.add_order(standard(1, 10)).expect("admit");
        level.add_order(standard(2, 10)).expect("admit");

        let result = take(&level, 4, 100);
        assert_eq!(maker_ids(&result), ids(&[2]));
        assert_eq!(queue_ids(&level), ids(&[2, 1]));

        let result = take(&level, 6, 101);
        assert_eq!(maker_ids(&result), ids(&[2]));
        assert_eq!(queue_ids(&level), ids(&[1]));
    }

    #[test]
    fn test_lifo_quantity_decrease_refreshes_to_front() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        set_quantity(&level, 1, 5);
        assert_eq!(queue_ids(&level), ids(&[1, 3, 2]));
        assert_eq!(level.visible_quantity(), 25);
    }

    #[test]
    fn test_lifo_quantity_increase_refreshes_to_front() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        set_quantity(&level, 2, 20);
        assert_eq!(queue_ids(&level), ids(&[2, 3, 1]));
        assert_eq!(level.visible_quantity(), 40);

        let result = take(&level, 20, 100);
        assert_eq!(maker_ids(&result), ids(&[2]));
    }

    #[test]
    fn test_lifo_unchanged_amend_keeps_place() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        set_quantity(&level, 1, 10);
        assert_eq!(queue_ids(&level), ids(&[3, 2, 1]));
    }

    #[test]
    fn test_fifo_decrease_still_keeps_place() {
        let level = PriceLevel::new(PRICE);
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        set_quantity(&level, 1, 5);
        assert_eq!(queue_ids(&level), ids(&[1, 2, 3]));
        set_quantity(&level, 1, 20);
        assert_eq!(queue_ids(&level), ids(&[2, 3, 1]));
    }

    #[test]
    fn test_lifo_iceberg_replenishment_moves_to_back() {
        let level = lifo_level();
        level.add_order(standard(1, 10)).expect("admit");
        level.add_order(iceberg(2, 5, 20)).expect("admit");
        assert_eq!(queue_ids(&level), ids(&[2, 1]));

        // Consume the iceberg's visible tranche exactly: the replenished
        // tranche is not a fresh quote, so it goes behind order 1.
        let result = take(&level, 5, 100);
        assert_eq!(maker_ids(&result), ids(&[2]));
        assert_eq!(queue_ids(&level), ids(&[1, 2]));

        // A fresh order still lands in front of everything.
        level.add_order(standard(3, 10)).expect("admit");
        assert_eq!(queue_ids(&level), ids(&[3, 1, 2]));
    }

    #[test]
    fn test_lifo_cancel_removes_from_middle() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        level
            .update_order(OrderUpdate::Cancel {
                order_id: Id::from_u64(2),
            })
            .expect("cancel");
        assert_eq!(queue_ids(&level), ids(&[3, 1]));
        assert_eq!(level.visible_quantity(), 20);
    }

    #[test]
    fn test_lifo_snapshot_round_trip_keeps_order_and_fresh_orders_go_first() {
        let level = lifo_level();
        for id in 1..=3 {
            level.add_order(standard(id, 10)).expect("admit");
        }
        set_quantity(&level, 1, 7); // order now [1, 3, 2]

        let snapshot = level.snapshot().expect("snapshot");
        let json = PriceLevelSnapshotPackage::new(snapshot)
            .expect("package")
            .to_json()
            .expect("json");
        let package = PriceLevelSnapshotPackage::from_json(&json).expect("decode");
        let restored = PriceLevel::from_snapshot_with_priority(
            package.into_snapshot().expect("verify"),
            QueuePriority::Lifo,
        )
        .expect("restore");

        assert_eq!(restored.priority(), QueuePriority::Lifo);
        assert_eq!(queue_ids(&restored), ids(&[1, 3, 2]));
        assert_eq!(restored.visible_quantity(), 27);

        restored.add_order(standard(4, 10)).expect("admit");
        assert_eq!(queue_ids(&restored), ids(&[4, 1, 3, 2]));

        let result = take(&restored, 37, 100);
        assert_eq!(maker_ids(&result), ids(&[4, 1, 3, 2]));
    }
}
