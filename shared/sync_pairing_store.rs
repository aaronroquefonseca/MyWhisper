use super::{Store, dump_addresses, merge_addresses, now_ms};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};

pub(crate) struct OutgoingDelivery {
    pub ticket: String,
    pub explicit_address: String,
    pub delivered: bool,
}

impl Store {
    pub(super) fn queue_outgoing(
        &self,
        node_id: &str,
        name: &str,
        addresses: &[String],
        allow_revoked: bool,
    ) -> rusqlite::Result<bool> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        if !allow_revoked && self.is_revoked(node_id)? {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "peer revoked".into(),
            ));
        }
        let peer = self.get_peer(node_id)?;
        let merged = merge_addresses(
            peer.as_ref().map_or(&[], |p| p.addresses.as_slice()),
            addresses,
        );
        tx.execute(
            "INSERT INTO devices
                 (node_id, name, addresses, outgoing, last_seen, pairing_ticket, pairing_address)
             VALUES (?1, ?2, ?3, 1, ?4, hex(randomblob(16)), ?5)
             ON CONFLICT (node_id) DO UPDATE SET
                 name = CASE WHEN excluded.name = '' THEN devices.name ELSE excluded.name END,
                 addresses = excluded.addresses, last_seen = excluded.last_seen,
                 outgoing = CASE WHEN trusted = 0 THEN 1 ELSE outgoing END,
                 pairing_ticket = CASE WHEN trusted = 0 THEN excluded.pairing_ticket ELSE pairing_ticket END,
                 pairing_address = CASE WHEN trusted = 0 AND excluded.pairing_address <> ''
                                        THEN excluded.pairing_address ELSE pairing_address END,
                 pairing_delivered = CASE WHEN trusted = 0 THEN 0 ELSE pairing_delivered END",
            (
                node_id,
                name,
                dump_addresses(&merged),
                now_ms() / 1000,
                addresses.first().map_or("", String::as_str),
            ),
        )?;
        super::bump_gen(&tx);
        tx.commit()?;
        super::bump_data_gen();
        Ok(peer.is_none())
    }

    /// A ticket ties each dial to the specific local consent that queued it.
    /// The empty ticket is reserved for outgoing requests from older builds.
    pub(crate) fn outgoing_delivery(
        &self,
        node_id: &str,
    ) -> rusqlite::Result<Option<OutgoingDelivery>> {
        self.conn
            .query_row(
                "SELECT pairing_ticket, pairing_address, pairing_delivered FROM devices
             WHERE node_id = ?1 AND outgoing = 1 AND trusted = 0",
                [node_id],
                |row| {
                    Ok(OutgoingDelivery {
                        ticket: row.get(0)?,
                        explicit_address: row.get(1)?,
                        delivered: row.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub(crate) fn mark_pairing_delivered(
        &self,
        node_id: &str,
        ticket: &str,
    ) -> rusqlite::Result<bool> {
        let changed = self.conn.execute(
            "UPDATE devices SET pairing_delivered = 1
             WHERE node_id = ?1 AND pairing_ticket = ?2 AND outgoing = 1 AND trusted = 0",
            (node_id, ticket),
        )? != 0;
        if changed {
            super::bump_data_gen();
        }
        Ok(changed)
    }

    /// Refresh a verified initiator-side contact only while the dial still
    /// has consent. A cancelled request can never be inserted as incoming.
    pub(crate) fn observe_dial_peer(
        &self,
        node_id: &str,
        name: &str,
        addresses: &[String],
        ticket: Option<&str>,
    ) -> rusqlite::Result<bool> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let Some(peer) = self.get_peer(node_id)? else {
            return Ok(false);
        };
        let allowed = match ticket {
            Some(ticket) => self
                .outgoing_delivery(node_id)?
                .is_some_and(|entry| entry.ticket == ticket),
            None => peer.trusted,
        };
        if !allowed {
            return Ok(false);
        }
        let merged = merge_addresses(&peer.addresses, addresses);
        tx.execute(
            "UPDATE devices SET name = ?2, addresses = ?3, last_seen = ?4 WHERE node_id = ?1",
            (
                node_id,
                if name.is_empty() { &peer.name } else { name },
                dump_addresses(&merged),
                now_ms() / 1000,
            ),
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Commit the authenticated incoming request and any mutual consent
    /// together, before the responder acknowledges either outcome.
    pub(crate) fn record_incoming_contact(
        &self,
        node_id: &str,
        name: &str,
        addresses: &[String],
    ) -> rusqlite::Result<(bool, bool)> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let is_new = self.record_seen(node_id, name, addresses)?;
        let mut trusted = self.get_peer(node_id)?.is_some_and(|peer| peer.trusted);
        let mut changed = is_new;
        if !trusted {
            trusted = Self::promote_outgoing(&tx, node_id, None)?;
            if trusted {
                Self::finish_outgoing_promotion(&tx, node_id)?;
                changed = true;
            } else {
                changed |= self.mark_incoming_request(node_id)?;
            }
        }
        tx.commit()?;
        if changed {
            super::bump_data_gen();
        }
        Ok((is_new, trusted))
    }

    pub(super) fn promote_outgoing(
        tx: &Transaction<'_>,
        node_id: &str,
        ticket: Option<&str>,
    ) -> rusqlite::Result<bool> {
        Ok(tx.execute(
            "UPDATE devices SET trusted = 1, pending = 0, outgoing = 0, introducer = 1,
                                pairing_ticket = '', pairing_address = '', pairing_delivered = 0
             WHERE node_id = ?1 AND outgoing = 1 AND trusted = 0
                   AND (?2 IS NULL OR pairing_ticket = ?2)",
            (node_id, ticket),
        )? != 0)
    }
}
