//! Sends emails.

use lettre::message::{Attachment, Mailbox, Message, MultiPart, SinglePart, header::ContentType};
use lettre::transport::stub::AsyncStubTransport;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use reoxide_entity::event_log;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait};

use crate::settings;

mod html;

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
    /// Sender of every email, if the server was started with one.
    sender: Option<Mailbox>,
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
        Ok(Self { transport, admin_url: admin_url.to_owned(), sender: None })
    }

    /// Accepts every message and keeps it.
    pub fn stub(admin_url: &str) -> Self {
        let transport = Transport::Stub(AsyncStubTransport::new_ok());
        Self { transport, admin_url: admin_url.to_owned(), sender: None }
    }

    /// Sends every email from this address, whatever the settings say.
    #[must_use]
    pub fn with_sender(mut self, sender: Option<Mailbox>) -> Self {
        self.sender = sender;
        self
    }

    /// The settings, with the sender the server was started with in place of the one in them.
    pub fn fixed(&self, config: &settings::Email) -> settings::Email {
        let mut config = config.clone();
        if let Some(sender) = &self.sender {
            config.from_name = sender.name.clone().unwrap_or_default();
            config.from_address = sender.email.to_string();
        }
        config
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
        let from = email.from.mailbox()?;
        let sender = self.sender.clone().unwrap_or_else(|| from.clone());
        let domain = sender.email.domain().to_owned();
        let message = Message::builder().from(sender.clone());
        // Replies still reach whoever the email is from, such as a manager.
        let message = if from.email == sender.email { message } else { message.reply_to(from) };
        let page = html::render(&email.subject, &email.text);
        let logo = ContentType::parse("image/png")?;
        let logo = Attachment::new_inline(html::LOGO_ID.to_owned()).body(html::LOGO.to_vec(), logo);
        let body = MultiPart::alternative()
            .singlepart(SinglePart::plain(email.text.clone()))
            .multipart(MultiPart::related().singlepart(SinglePart::html(page)).singlepart(logo));
        // On the domain of the sender, as relays add one of their own to emails without it, and spam
        // filters do not like that.
        let id = format!("<{}@{}>", uuid::Uuid::now_v7().simple(), domain);
        let message = message
            .message_id(Some(id))
            .to(email.to.mailbox()?)
            .subject(one_line(&email.subject))
            .multipart(body)?;
        match &self.transport {
            Transport::None => anyhow::bail!("no mail server is configured"),
            Transport::Smtp(smtp) => drop(smtp.send(message).await?),
            Transport::Stub(stub) => stub.send(message).await?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::DatabaseConnection;

    use super::*;

    /// A database that is never reached: every query fails.
    async fn nowhere() -> sea_orm::DatabaseConnection {
        let mut options = sea_orm::ConnectOptions::new("postgres://nobody@127.0.0.1:1/none");
        options.connect_lazy(true).acquire_timeout(std::time::Duration::from_millis(100));
        sea_orm::Database::connect(options).await.unwrap()
    }

    fn email(from: &str, to: &str) -> Email {
        Email {
            kind: "status_mailed",
            object_id: 1,
            from: Person::new("Ad Operations", from),
            to: Person::new("Alex", to),
            subject: "Campaign activated: Shop".into(),
            text: "Dear Alex,\n".into(),
        }
    }

    #[tokio::test]
    async fn emails_go_out_only_when_they_can() {
        // Any use of it would fail.
        let nowhere = DatabaseConnection::default();
        let config = settings::Email::default();
        let stub = Mailer::stub("https://admin.example");
        let usual = email("ads@example.com", "alex@example.com");
        let off = settings::Email { enabled: false, ..config.clone() };
        assert!(!stub.send(&nowhere, &off, &usual).await, "turned off");
        assert!(!stub.send(&nowhere, &config, &email("ads@example.com", " ")).await, "nobody");
        assert!(stub.sent().await.is_empty());
        let none = Mailer::default();
        assert!(!none.send(&nowhere, &config, &usual).await, "no mail server");
        assert!(none.sent().await.is_empty(), "only a stub keeps what it sends");
        let error = none.deliver(&usual).await.unwrap_err();
        assert_eq!(error.to_string(), "no mail server is configured");
    }

    #[tokio::test]
    async fn an_email_counts_as_sent_even_if_it_cannot_be_logged() {
        let nowhere = nowhere().await;
        let config = settings::Email::default();
        let stub = Mailer::stub("https://admin.example");
        assert!(stub.send(&nowhere, &config, &email("ads@example.com", "alex@example.com")).await);
        assert_eq!(stub.sent().await.len(), 1);
        let unknown_sender = email("ads at example.com", "alex@example.com");
        assert!(!stub.send(&nowhere, &config, &unknown_sender).await);
        assert_eq!(stub.sent().await.len(), 1);
    }
}
