//! The mail module's code as a WebAssembly component (world `i3cm:module@0.13.0`): dispatches operations
//! by name to `mail-logic`, with the kernel's connection as host. Contents are always written
//! through upload handles. An unknown operation name gives `mail.unknown_operation`; parameters that are not JSON
//! count as none.

wit_bindgen::generate!({ path: "../wit", world: "module" });

use serde_json::{Value, json};

/// Every operation `run` dispatches, in the order of the match below (for the hint of an unknown
/// name).
const OPERATIONS: [&str; 69] = [
    "import",
    "createMailbox",
    "linkMailboxRoom",
    "checkMailboxRoom",
    "reply",
    "compose",
    "draft",
    "forward",
    "checkForwarded",
    "send",
    "sendJob",
    "sendRendered",
    "checkLetterhead",
    "checkLetterheadSeries",
    "checkMail",
    "cancelCampaign",
    "pauseCampaign",
    "resumeCampaign",
    "deleteCampaign",
    "fillWindow",
    "endDeposits",
    "sent",
    "archiveJob",
    "storeArchivePdf",
    "failArchivePdf",
    "tnefJob",
    "addTnefParts",
    "failTnef",
    "checkAttachment",
    "depositPreview",
    "confirmDeposit",
    "deposit",
    "depositJob",
    "beginDeposit",
    "deposited",
    "draftsFolderFound",
    "createConnectionMailbox",
    "createOwnMailbox",
    "checkDeposit",
    "placeWork",
    "followMailbox",
    "settleClone",
    "setup",
    "cancelSend",
    "prepareStock",
    "freezeStock",
    "retryArchive",
    "checkModuleOnly",
    "checkArchivePdf",
    "addSource",
    "cutJob",
    "cutMail",
    "failCut",
    "retryCut",
    "recheckJob",
    "recheckMail",
    "failRecheck",
    "beginAttempt",
    "recordAttempt",
    "resolveUnclear",
    "withdrawSending",
    "upgradeStock",
    "placeSendOrder",
    "onSendOrderDetached",
    "checkSending",
    "upgradeSending",
    "convertStock",
    "releaseReferences",
    "dropMailboxRoom",
];

struct Mail;

struct Kernel<'a>(&'a Connection);

fn parse(text: String) -> Result<Value, String> {
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

impl mail_logic::Host for Kernel<'_> {
    // an object the open order deleted reads as gone, as on earlier kernels
    fn get(&self, id: &str) -> Result<Value, String> {
        mail_logic::gone(parse(self.0.get(id)?)?, id)
    }

    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        parse(self.0.query(type_, &filter.to_string())?)
    }

    // every order's local names are scoped (`mail_logic::scope`): the kernel keeps them for the
    // whole frame (the operation), across its orders
    fn order(&self, ops: &Value) -> Result<Value, String> {
        mail_logic::scope::write_scoped(ops, |o| parse(self.0.order(&o.to_string())?))
    }

    fn uploads(&self) -> bool {
        true
    }

    fn upload(&self, ticket: &str) -> Result<Vec<u8>, String> {
        self.0.upload(ticket)
    }

    fn put_upload(
        &self,
        data: &[u8],
        _media_type: &str,
        _filename: &str,
    ) -> Result<String, String> {
        self.0.put_upload(data)
    }

    fn put_upload_as_system(
        &self,
        data: &[u8],
        _media_type: &str,
        _filename: &str,
    ) -> Result<String, String> {
        self.0.impersonate("mail:system")?.put_upload(data)
    }

    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.content(id)
    }

    fn content_ticket(&self, id: &str) -> Result<String, String> {
        self.0.content_ticket(id)
    }

    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.0.impersonate("mail:system")?.content(id)
    }

    fn content_ticket_as_system(&self, id: &str) -> Result<String, String> {
        self.0.impersonate("mail:system")?.content_ticket(id)
    }

    fn text(&self, id: &str, text_type: &str) -> Result<String, String> {
        self.0.text(id, text_type)
    }

    fn text_as_system(&self, id: &str, text_type: &str) -> Result<String, String> {
        self.0.impersonate("mail:system")?.text(id, text_type)
    }

    // no fallback room: every object the module asks `create@…` at lies in a room of its own
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.0.may(id, art, None)
    }

    fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String> {
        self.0.impersonate("mail:system")?.may(id, art, None)
    }

    fn call_as_system(&self, op: &str, params: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .call(op, &params.to_string())?,
        )
    }

    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        parse(self.0.call(op, &params.to_string())?)
    }

    /// Calls of other modules' operations: only those of the `dms` the module requires (0.6.0 or
    /// later, with `dms:Channel`): the room alignment, and the channel operations `adoptChannel`
    /// and `mayIngest`. The interface offers no way to ask for an operation first while a refused
    /// call aborts the order, so nothing else is offered.
    fn offers(&self, op: &str) -> bool {
        matches!(
            op,
            "dms:alignRooms" | "dms:adoptChannel" | "dms:mayIngest" | "tpl:publish"
        )
    }

    fn me(&self) -> Result<String, String> {
        Ok(self.0.me())
    }

    fn is_system(&self) -> Result<bool, String> {
        Ok(self.0.me() == self.0.impersonate("mail:system")?.me())
    }

    fn system_account(&self) -> Result<String, String> {
        Ok(self.0.impersonate("mail:system")?.me())
    }

    fn rooms(&self) -> Result<Value, String> {
        parse(self.0.rooms()?)
    }

    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        mail_logic::gone(parse(self.0.impersonate("mail:system")?.get(id)?)?, id)
    }

    fn ends_as_system(
        &self,
        id: &str,
        end: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<String>, String> {
        let text = self
            .0
            .impersonate("mail:system")?
            .ends(id, end, offset, limit)?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .query(type_, &filter.to_string())?,
        )
    }

    fn order_as_owner(&self, ops: &Value) -> Result<Value, String> {
        let owner = self.0.impersonate("mail:owner")?;
        mail_logic::scope::write_scoped(ops, |o| parse(owner.order(&o.to_string())?))
    }

    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        // the catalog names carriers qualified with the module
        let system = self.0.impersonate("mail:system")?;
        mail_logic::scope::write_scoped(ops, |o| parse(system.order(&o.to_string())?))
    }

    // explicit transactions of the carrier (WIT 0.13.0): beside the open order, their errors come
    // back to the code and abort nothing but the transaction
    fn transactions(&self) -> bool {
        true
    }

    fn begin_transaction_as_system(&self, request: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .begin_transaction(&request.to_string())?,
        )
    }

    fn order_in_transaction_as_system(&self, tx: &str, order: &Value) -> Result<Value, String> {
        let system = self.0.impersonate("mail:system")?;
        let mut order = order.clone();
        order["transaction"] = json!(tx);
        mail_logic::scope::write_scoped(&order, |o| parse(system.order(&o.to_string())?))
    }

    fn end_transaction_as_system(&self, tx: &str, request: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .end_transaction(tx, &request.to_string())?,
        )
    }

    fn rollback_transaction_as_system(&self, tx: &str) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .rollback_transaction(tx)?,
        )
    }

    fn fail_as_system(&self, id: &str, request: &Value) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .fail(id, &request.to_string())?,
        )
    }

    // what would stand in the way of deleting objects in the open order (kernel 0.13.0-beta.1)
    fn blockers_as_system(&self, ids: &[String]) -> Result<Value, String> {
        parse(self.0.impersonate("mail:system")?.blockers(ids)?)
    }

    // seats (kernel feature `seats`)
    fn seats_of_as_system(&self, carrier: &str) -> Result<Value, String> {
        parse(self.0.impersonate("mail:system")?.seats_of(carrier)?)
    }

    fn seat_holders_as_system(&self, room: &str, seat: Option<&str>) -> Result<Value, String> {
        parse(
            self.0
                .impersonate("mail:system")?
                .seat_holders(room, seat)?,
        )
    }

    // protected rooms (kernel feature `host-room-protection`), in the caller's identity
    fn room_protection(&self, room: &str) -> Result<Value, String> {
        parse(self.0.room_protection(room)?)
    }

    fn room_protection_as_system(&self, room: &str) -> Result<Value, String> {
        parse(self.0.impersonate("mail:system")?.room_protection(room)?)
    }
}

impl Guest for Mail {
    fn run(conn: &Connection, op: String, params: String) -> Result<String, String> {
        let mut params: Value = serde_json::from_str(&params).unwrap_or(Value::Null);
        mail_logic::tickets_as_uploads(&mut params);
        let host = Kernel(conn);
        match op.as_str() {
            "import" => mail_logic::import(&host, &params).map(|v| v.to_string()),
            "createMailbox" => mail_logic::create_mailbox(&host, &params).map(|v| v.to_string()),
            "linkMailboxRoom" => {
                mail_logic::link_mailbox_room(&host, &params).map(|v| v.to_string())
            }
            "checkMailboxRoom" => {
                mail_logic::check_mailbox_room(&host, &params).map(|v| v.to_string())
            }
            "reply" => mail_logic::reply(&host, &params).map(|v| v.to_string()),
            "compose" => mail_logic::compose(&host, &params).map(|v| v.to_string()),
            "draft" => mail_logic::draft(&host, &params).map(|v| v.to_string()),
            "forward" => mail_logic::forward(&host, &params).map(|v| v.to_string()),
            "checkForwarded" => mail_logic::check_forwarded(&host, &params).map(|v| v.to_string()),
            "send" => mail_logic::send(&host, &params).map(|v| v.to_string()),
            "sendJob" => mail_logic::send_job(&host, &params).map(|v| v.to_string()),
            "sendRendered" => mail_logic::send_rendered(&host, &params).map(|v| v.to_string()),
            "checkLetterhead" => {
                mail_logic::check_letterhead(&host, &params).map(|v| v.to_string())
            }
            "checkLetterheadSeries" => {
                mail_logic::check_letterhead_series(&host, &params).map(|v| v.to_string())
            }
            "checkMail" => mail_logic::check_mail(&host, &params).map(|v| v.to_string()),
            "cancelCampaign" => mail_logic::cancel_campaign(&host, &params).map(|v| v.to_string()),
            "pauseCampaign" => mail_logic::pause_campaign(&host, &params).map(|v| v.to_string()),
            "resumeCampaign" => mail_logic::resume_campaign(&host, &params).map(|v| v.to_string()),
            "deleteCampaign" => mail_logic::delete_campaign(&host, &params).map(|v| v.to_string()),
            "fillWindow" => mail_logic::fill_window(&host, &params).map(|v| v.to_string()),
            "endDeposits" => mail_logic::end_deposits(&host, &params).map(|v| v.to_string()),
            "sent" => mail_logic::sent(&host, &params).map(|v| v.to_string()),
            "archiveJob" => mail_logic::archive_job(&host, &params).map(|v| v.to_string()),
            "storeArchivePdf" => {
                mail_logic::store_archive_pdf(&host, &params).map(|v| v.to_string())
            }
            "attachArchivePdf" => {
                mail_logic::attach_archive_pdf(&host, &params).map(|v| v.to_string())
            }
            "freezeReady" => mail_logic::freeze_ready(&host, &params).map(|v| v.to_string()),
            "recordDeliveryEvent" => {
                mail_logic::record_delivery_event(&host, &params).map(|v| v.to_string())
            }
            "onOrderDetached" => {
                mail_logic::on_order_detached(&host, &params).map(|v| v.to_string())
            }
            "tnefJob" => mail_logic::tnef_job(&host, &params).map(|v| v.to_string()),
            "addTnefParts" => mail_logic::add_tnef_parts(&host, &params).map(|v| v.to_string()),
            "cutJob" => mail_logic::cut::cut_job(&host, &params).map(|v| v.to_string()),
            "cutMail" => mail_logic::cut::cut_mail(&host, &params).map(|v| v.to_string()),
            "failCut" => mail_logic::cut::fail_cut(&host, &params).map(|v| v.to_string()),
            "retryCut" => mail_logic::cut::retry_cut(&host, &params).map(|v| v.to_string()),
            "recheckJob" => mail_logic::recheck_job(&host, &params).map(|v| v.to_string()),
            "recheckMail" => mail_logic::recheck_mail(&host, &params).map(|v| v.to_string()),
            "beginAttempt" => mail_logic::begin_attempt(&host, &params).map(|v| v.to_string()),
            "recordAttempt" => mail_logic::record_attempt(&host, &params).map(|v| v.to_string()),
            "resolveUnclear" => mail_logic::resolve_unclear(&host, &params).map(|v| v.to_string()),
            "withdrawSending" => {
                mail_logic::withdraw_sending(&host, &params).map(|v| v.to_string())
            }
            "upgradeStock" => mail_logic::upgrade_stock(&host, &params).map(|v| v.to_string()),
            "placeSendOrder" => mail_logic::place_send_order(&host, &params).map(|v| v.to_string()),
            "onSendOrderDetached" => {
                mail_logic::on_send_order_detached(&host, &params).map(|v| v.to_string())
            }
            "checkSending" => mail_logic::check_sending(&host, &params).map(|v| v.to_string()),
            "upgradeSending" => mail_logic::upgrade_sending(&host, &params).map(|v| v.to_string()),
            "convertStock" => mail_logic::convert_stock(&host, &params).map(|v| v.to_string()),
            "checkAttachment" => {
                mail_logic::check_attachment(&host, &params).map(|v| v.to_string())
            }
            "depositPreview" => mail_logic::deposit_preview(&host, &params).map(|v| v.to_string()),
            "confirmDeposit" => mail_logic::confirm_deposit(&host, &params).map(|v| v.to_string()),
            "deposit" => mail_logic::deposit(&host, &params).map(|v| v.to_string()),
            "depositJob" => mail_logic::deposit_job(&host, &params).map(|v| v.to_string()),
            "beginDeposit" => mail_logic::begin_deposit(&host, &params).map(|v| v.to_string()),
            "deposited" => mail_logic::deposited(&host, &params).map(|v| v.to_string()),
            "draftsFolderFound" => {
                mail_logic::drafts_folder_found(&host, &params).map(|v| v.to_string())
            }
            "createOwnMailbox" => {
                mail_logic::create_own_mailbox(&host, &params).map(|v| v.to_string())
            }
            "createConnectionMailbox" => {
                mail_logic::create_connection_mailbox(&host, &params).map(|v| v.to_string())
            }
            "checkDeposit" => mail_logic::check_deposit(&host, &params).map(|v| v.to_string()),
            "placeWork" => mail_logic::place_work(&host, &params).map(|v| v.to_string()),
            "followMailbox" => mail_logic::follow_mailbox(&host, &params).map(|v| v.to_string()),
            "settleClone" => mail_logic::settle_clone(&host, &params).map(|v| v.to_string()),
            "setup" => mail_logic::setup(&host, &params).map(|v| v.to_string()),
            "cancelSend" => mail_logic::cancel_send(&host, &params).map(|v| v.to_string()),
            "prepareStock" => mail_logic::prepare_stock(&host, &params).map(|v| v.to_string()),
            "freezeStock" => mail_logic::freeze_stock(&host, &params).map(|v| v.to_string()),
            "checkModuleOnly" => {
                mail_logic::check_module_only(&host, &params).map(|v| v.to_string())
            }
            "checkArchivePdf" => {
                mail_logic::check_archive_pdf(&host, &params).map(|v| v.to_string())
            }
            "addSource" => mail_logic::add_source(&host, &params).map(|v| v.to_string()),
            "releaseReferences" => {
                mail_logic::release_references(&host, &params).map(|v| v.to_string())
            }
            "dropMailboxRoom" => {
                mail_logic::drop_mailbox_room(&host, &params).map(|v| v.to_string())
            }
            other => Err(mail_logic::error(
                "mail.unknown_operation",
                "no such operation",
                json!({ "op": other, "hint": format!("the operations are {}", OPERATIONS.join(", ")) }),
            )),
        }
    }
}

export!(Mail);
