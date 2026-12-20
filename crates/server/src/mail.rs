//! Sends emails.

use lettre::message::{Mailbox, Message, header::ContentType};
use lettre::transport::stub::AsyncStubTransport;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use reoxide_entity::event_log;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait};

use crate::settings;

#[derive(Debug, Clone, Default)]
enum Transport {
    /// No mail server is configured.
    #[default]
    None,
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    /// Keeps messages in memory, for tests.
    Stub(AsyncStubTransport),
}

#[derive(Debug, Clone, Default)]
pub struct Mailer {
    transport: Transport,
    /// Address of the admin, for links.
    pub admin_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct Email {
    /// What the event log calls it, and the object it is about.
    pub kind: &'static str,
    pub object_id: i64,
    pub from: Person,
    pub to: Person,
    pub subject: String,
    pub text: String,
}

impl Person {
    pub fn new(name: &str, address: &str) -> Self {
        Self { name: one_line(name), address: address.trim().to_owned() }
    }

    fn mailbox(&self) -> anyhow::Result<Mailbox> {
        let name = Some(self.name.clone()).filter(|name| !name.is_empty());
        Ok(Mailbox::new(name, self.address.parse::<Address>()?))
    }
}

/// Names end up in headers and in text that readers take for ours.
pub fn one_line(value: &str) -> String {
    let lines = value.split(char::is_control).map(str::trim).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join(" ")
}

impl Mailer {
    pub fn new(smtp_url: Option<&str>, admin_url: &str) -> anyhow::Result<Self> {
        let transport = match smtp_url.filter(|url| !url.is_empty()) {
            Some(url) => {
                Transport::Smtp(AsyncSmtpTransport::<Tokio1Executor>::from_url(url)?.build())
            }
            None => Transport::None,
        };
        Ok(Self { transport, admin_url: admin_url.to_owned() })
    }

    /// Accepts every message and keeps it.
    pub fn stub(admin_url: &str) -> Self {
        let transport = Transport::Stub(AsyncStubTransport::new_ok());
        Self { transport, admin_url: admin_url.to_owned() }
    }

    /// Messages a stub has accepted: recipients and content.
    pub async fn sent(&self) -> Vec<(Vec<String>, String)> {
        let Transport::Stub(stub) = &self.transport else { return Vec::new() };
        let messages = stub.messages().await;
        let recipients = |envelope: &lettre::address::Envelope| {
            envelope.to().iter().map(ToString::to_string).collect()
        };
        messages.iter().map(|(envelope, text)| (recipients(envelope), text.clone())).collect()
    }

    pub fn is_available(&self) -> bool {
        !matches!(self.transport, Transport::None)
    }

    /// Returns whether the mail server took the message. Failures are logged and not repeated.
    pub async fn send(
        &self,
        db: &impl ConnectionTrait,
        config: &settings::Email,
        email: &Email,
    ) -> bool {
        if !config.enabled || !self.is_available() || email.to.address.is_empty() {
            return false;
        }
        let result = self.deliver(email).await;
        let (kind, details) = match &result {
            Ok(()) if config.log_outgoing => (email.kind, email.text.clone()),
            Ok(()) => return true,
            Err(error) => {
                tracing::error!(%error, kind = email.kind, "email was not sent");
                ("mail_failed", format!("{error:#}"))
            }
        };
        let entry = event_log::ActiveModel {
            kind: Set(kind.to_owned()),
            object_id: Set(Some(email.object_id)),
            details: Set(format!(
                "{}\n{} <{}>\n\n{details}",
                email.subject, email.to.name, email.to.address
            )),
            ..Default::default()
        };
        if let Err(error) = entry.insert(db).await {
            tracing::error!(%error, "event is not logged");
        }
        result.is_ok()
    }

    async fn deliver(&self, email: &Email) -> anyhow::Result<()> {
        let message = Message::builder()
            .from(email.from.mailbox()?)
            .to(email.to.mailbox()?)
            .subject(one_line(&email.subject))
            .header(ContentType::TEXT_PLAIN)
            .body(email.text.clone())?;
        match &self.transport {
            Transport::None => anyhow::bail!("no mail server is configured"),
            Transport::Smtp(smtp) => drop(smtp.send(message).await?),
            Transport::Stub(stub) => stub.send(message).await?,
        }
        Ok(())
    }
}
