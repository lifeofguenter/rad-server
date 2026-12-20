//! What the admin API answers if something is not possible.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sea_orm::{DbErr, SqlErr};
use serde::Serialize;
use serde::de::DeserializeOwned;
use ts_rs::TS;
use validator::{Validate, ValidationError, ValidationErrors, ValidationErrorsKind};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Please log in")]
    Unauthenticated,
    /// Between the password and the second factor.
    #[error("This took too long. Please log in again")]
    LoginExpired,
    #[error("You do not have access to this")]
    Forbidden,
    #[error("You work as another account now")]
    OtherAccount,
    #[error("Not found")]
    NotFound,
    #[error("Too many attempts. Try again later")]
    TooManyAttempts,
    #[error("{0}")]
    Malformed(String),
    /// Possible in principle, but not in the current state.
    #[error("{0}")]
    Refused(String),
    #[error("Please check the marked fields")]
    Invalid(#[from] ValidationErrors),
    #[error("Something went wrong")]
    Internal(anyhow::Error),
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Problem {
    pub message: String,
    /// What is wrong with single fields.
    pub fields: BTreeMap<String, String>,
}

impl Error {
    pub fn refused(message: impl Into<String>) -> Self {
        Self::Refused(message.into())
    }

    /// One field with a problem.
    pub fn field(name: &'static str, message: impl Into<String>) -> Self {
        let mut errors = ValidationErrors::new();
        errors.add(name, problem(message));
        Self::Invalid(errors)
    }
}

pub fn problem(message: impl Into<String>) -> ValidationError {
    ValidationError::new("invalid").with_message(message.into().into())
}

/// What is wrong with single fields, for checks of the whole form to add to. That way everything
/// is reported at once.
pub fn problems_of(form: &impl Validate) -> ValidationErrors {
    form.validate().err().unwrap_or_default()
}

impl From<DbErr> for Error {
    fn from(error: DbErr) -> Self {
        match error.sql_err() {
            Some(SqlErr::UniqueConstraintViolation(_)) => Self::refused("This already exists"),
            Some(SqlErr::ForeignKeyConstraintViolation(_)) => Self::NotFound,
            _ => Self::Internal(error.into()),
        }
    }
}

impl From<redis::RedisError> for Error {
    fn from(error: redis::RedisError) -> Self {
        Self::Internal(error.into())
    }
}

impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

fn describe(error: &ValidationError) -> String {
    let param = |name: &str| error.params.get(name).map(|value| value.to_string());
    match (&error.message, error.code.as_ref()) {
        (Some(message), _) => message.to_string(),
        (None, "email") => "Not a valid email address".into(),
        (None, "url") => "Not a valid URL".into(),
        (None, "length") if param("min").is_some_and(|min| min == "1") => "Required".into(),
        (None, "length") => {
            format!("At most {} characters", param("max").unwrap_or_default())
        }
        (None, "range") => match (param("min"), param("max")) {
            (Some(min), Some(max)) => format!("Must be between {min} and {max}"),
            (Some(min), None) => format!("Must be at least {min}"),
            (None, Some(max)) => format!("Must be at most {max}"),
            (None, None) => "Out of range".into(),
        },
        _ => "Not valid".into(),
    }
}

/// Gathers the problems of a form and of the parts it consists of, by the name of their field.
fn collect(errors: &ValidationErrors, fields: &mut BTreeMap<String, String>) {
    for (name, kind) in errors.errors() {
        match kind {
            ValidationErrorsKind::Field(errors) => {
                let text: Vec<String> = errors.iter().map(describe).collect();
                fields.insert(name.to_string(), text.join(". "));
            }
            ValidationErrorsKind::Struct(part) => collect(part, fields),
            // Rows have no names, so their problems are listed with the whole list.
            ValidationErrorsKind::List(rows) => {
                let mut texts = Vec::new();
                for (index, row) in rows {
                    let mut problems = BTreeMap::new();
                    collect(row, &mut problems);
                    texts.extend(problems.into_iter().map(|(field, text)| {
                        format!("Row {}, {}: {text}", index + 1, field.replace('_', " "))
                    }));
                }
                fields.insert(name.to_string(), texts.join(". "));
            }
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Unauthenticated | Self::LoginExpired => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::OtherAccount => StatusCode::PRECONDITION_FAILED,
            Self::TooManyAttempts => StatusCode::TOO_MANY_REQUESTS,
            Self::Malformed(_) => StatusCode::BAD_REQUEST,
            Self::Refused(_) => StatusCode::CONFLICT,
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Internal(error) => {
                tracing::error!(error = format!("{error:#}"), "request failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let mut fields = BTreeMap::new();
        if let Self::Invalid(errors) = &self {
            collect(errors, &mut fields);
        }
        (status, Json(Problem { message: self.to_string(), fields })).into_response()
    }
}

/// A JSON body that passed its validation.
pub struct Valid<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Validate> FromRequest<S> for Valid<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &S) -> Result<Self, Error> {
        let Json(value) = Json::<T>::from_request(request, state)
            .await
            .map_err(|rejection| Error::Malformed(rejection.body_text()))?;
        value.validate()?;
        Ok(Self(value))
    }
}
