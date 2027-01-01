//! Has text written by the chosen provider, for whatever feature asks.

use std::mem;
use std::sync::Arc;

use super::Session;
use super::platform::Asking;
use crate::secrets::{ApiKey, SecretError};
use crate::services::{Failure, FailureKind};
use crate::settings::{OwnModel, Settings, text_account};
use crate::text::{Message, Request, Sending, TextService};

/// How far the request is. There is one at a time, as there is one pop-up.
enum Progress {
    /// Nothing is on its way.
    Idle,
    /// Waiting for the key; nothing has been sent.
    WaitsForKey {
        session: Session,
        service: Arc<dyn TextService>,
        request: Request,
    },
    /// Asked for.
    Coming {
        session: Session,
        /// Dropping this cancels it.
        _sending: Sending,
    },
}

/// The one request for text, from the choice of the provider to its last word.
pub(super) struct TextFlow {
    services: Vec<Arc<dyn TextService>>,
    progress: Progress,
}

impl TextFlow {
    pub(super) fn new(services: Vec<Arc<dyn TextService>>) -> Self {
        Self {
            services,
            progress: Progress::Idle,
        }
    }

    /// The provider with this ID.
    pub(super) fn service(&self, id: &str) -> Option<&Arc<dyn TextService>> {
        self.services.iter().find(|known| known.id() == id)
    }

    /// Asks the feature's own provider and model, or else the ones chosen for all. They are read
    /// now, so that another try uses what was just put right
    /// in Settings. This takes the place of any request before.
    pub(super) fn ask(
        &mut self,
        platform: &mut impl Asking,
        session: Session,
        settings: Option<&Settings>,
        own: Option<&OwnModel>,
        instructions: String,
        messages: Vec<Message>,
    ) -> Result<(), Failure> {
        self.cancel();
        let (service, model) = self.chosen(settings, own)?;
        let (needs_key, account) = (service.needs_key(), text_account(service.id()));
        self.progress = Progress::WaitsForKey {
            session,
            service,
            request: Request {
                model,
                instructions,
                messages,
            },
        };
        if needs_key {
            platform.read_key(session, account);
            Ok(())
        } else {
            self.key_read(platform, Ok(Some(ApiKey::new(""))))
        }
    }

    /// The provider and model to ask.
    fn chosen(
        &self,
        settings: Option<&Settings>,
        own: Option<&OwnModel>,
    ) -> Result<(Arc<dyn TextService>, String), Failure> {
        let service = settings
            .and_then(|settings| {
                let common = &settings.text;
                self.service(own.map_or(common, |own| &own.provider))
            })
            .ok_or_else(|| Failure {
                kind: FailureKind::NoModel,
                message: "The chosen text provider is not available.".into(),
            })?;
        let model = own
            .and_then(|own| own.model.as_deref())
            .or_else(|| settings?.text_model(service.id()))
            .or(service.default_model())
            .ok_or_else(|| Failure {
                kind: FailureKind::NoModel,
                message: format!("No model is chosen for {}.", service.name()),
            })?;
        Ok((Arc::clone(service), model.to_owned()))
    }

    /// Whether the key read for this session is for the request.
    pub(super) fn awaits_key(&self, session: Session) -> bool {
        matches!(self.progress, Progress::WaitsForKey { session: asked, .. } if asked == session)
    }

    /// Sends the request that waits for this key.
    pub(super) fn key_read(
        &mut self,
        platform: &mut impl Asking,
        key: Result<Option<ApiKey>, SecretError>,
    ) -> Result<(), Failure> {
        let Progress::WaitsForKey {
            session,
            service,
            request,
        } = mem::replace(&mut self.progress, Progress::Idle)
        else {
            return Ok(());
        };
        let message = match key {
            Ok(Some(key)) => {
                self.progress = Progress::Coming {
                    session,
                    _sending: platform.send(session, service, key, request),
                };
                return Ok(());
            }
            Ok(None) => format!("No API key is saved for {}.", service.name()),
            Err(error) => format!("{error}."),
        };
        Err(Failure {
            kind: FailureKind::NoKey,
            message,
        })
    }

    /// Whether this is the request under way. A stopped or earlier one may still have something
    /// to say.
    pub(super) fn is_coming(&self, session: Session) -> bool {
        matches!(self.progress, Progress::Coming { session: asked, .. } if asked == session)
    }

    /// Stops the request, or takes in that it is over.
    pub(super) fn cancel(&mut self) {
        self.progress = Progress::Idle;
    }

    #[cfg(test)]
    pub(super) fn session(&self) -> Option<Session> {
        match self.progress {
            Progress::Coming { session, .. } | Progress::WaitsForKey { session, .. } => {
                Some(session)
            }
            Progress::Idle => None,
        }
    }
}
