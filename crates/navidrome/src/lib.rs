//! Navidrome's native library, smart playlists, artwork and file lyrics, with playback served
//! through the same signed routes its web player uses.

mod auth;
mod client;
mod lyrics;
mod playback;
mod wire;

use std::sync::Arc;

use anyhow::{Context as _, Result};
use async_trait::async_trait;
use music::features::{ArtistBios, Playcounts, PlaylistVisibility, Radio, SmartPlaylists};
use music::{
    Catalog, Features, MusicApi as _, MusicProvider, ProviderSession, Shape, SignIn, credentials,
};

use crate::playback::Factory;
pub use client::NavidromeClient;
pub use lyrics::NavidromeLyrics;

/// The stable name used by the provider and its lyrics source.
const NAME: &str = "Navidrome";
/// The first account keeps the unsuffixed slug used by older builds.
const SLUG: &str = "navidrome";

/// One server account. Its slug identifies its credentials, library and artwork caches.
pub struct NavidromeProvider {
    slug: &'static str,
}

impl NavidromeProvider {
    pub fn new() -> Self {
        Self { slug: SLUG }
    }

    async fn connect(
        slug: &'static str,
        server: String,
        username: String,
        password: String,
    ) -> Result<ProviderSession> {
        let server = auth::normalize_server(&server)?;
        let client = NavidromeClient::new(
            server.clone(),
            username.clone(),
            password.clone(),
            auth::Session::default(),
        );
        client
            .sign_in()
            .await
            .context("cannot sign in to the navidrome server")?;
        let profile = client
            .profile()
            .await
            .context("cannot reach the navidrome server")?;
        let smart_playlists = client.takes_smart_playlists().await;
        auth::store(
            slug,
            &auth::Credentials {
                server,
                username,
                password,
                session: client.session(),
            },
        )?;
        let api = Arc::new(client.clone());
        Ok(ProviderSession {
            profile,
            features: features(&api, smart_playlists),
            api,
            playback: Arc::new(Factory::new(client)),
            shape: Shape::Catalog(Catalog::Fixed),
            authenticated: true,
        })
    }

    async fn restore_stored(slug: &'static str) -> Result<Option<ProviderSession>> {
        let Some(mut remembered) = auth::load(slug) else {
            return Ok(None);
        };
        let client = NavidromeClient::new(
            remembered.server.clone(),
            remembered.username.clone(),
            remembered.password.clone(),
            remembered.session.clone(),
        );
        match client.profile().await {
            Ok(profile) => {
                let smart_playlists = client.takes_smart_playlists().await;
                let session = client.session();
                if session != remembered.session {
                    remembered.session = session;
                    if let Err(error) = auth::store(slug, &remembered) {
                        log::warn!("navidrome: cannot keep the renewed session: {error:#}");
                    }
                }
                let api = Arc::new(client.clone());
                Ok(Some(ProviderSession {
                    profile,
                    features: features(&api, smart_playlists),
                    api,
                    playback: Arc::new(Factory::new(client)),
                    shape: Shape::Catalog(Catalog::Fixed),
                    authenticated: true,
                }))
            }
            Err(error) if music::trouble::offline(&format!("{error:#}")) => Err(error),
            Err(error) => {
                log::warn!("navidrome: the stored session is no longer usable: {error:#}");
                Ok(None)
            }
        }
    }
}

/// What the native API implements. Smart rules depend on the signed-in server's version.
fn features(client: &Arc<NavidromeClient>, smart: bool) -> Features {
    Features::default()
        .fact(ArtistBios)
        .with::<dyn Radio>(client.clone())
        .with::<dyn PlaylistVisibility>(client.clone())
        .with_if::<dyn SmartPlaylists>(smart, || client.clone())
        .fact(Playcounts)
}

impl Default for NavidromeProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl MusicProvider for NavidromeProvider {
    fn name(&self) -> &'static str {
        NAME
    }

    fn slug(&self) -> &'static str {
        self.slug
    }

    fn kind(&self) -> &'static str {
        SLUG
    }

    fn keeps_several(&self) -> bool {
        true
    }

    fn spare(&self) -> Option<Arc<dyn MusicProvider>> {
        Some(Arc::new(Self {
            slug: credentials::fresh(SLUG),
        }))
    }

    fn siblings(&self) -> Vec<Arc<dyn MusicProvider>> {
        match self.slug == SLUG {
            true => credentials::slots(SLUG)
                .into_iter()
                .map(|slug| Arc::new(Self { slug }) as Arc<dyn MusicProvider>)
                .collect(),
            false => Vec::new(),
        }
    }

    fn sign_in_options(&self) -> Vec<SignIn> {
        vec![SignIn::Credentials {
            server: String::new(),
            username: String::new(),
            password: String::new(),
        }]
    }

    fn stored(&self) -> bool {
        auth::load(self.slug).is_some()
    }

    fn location(&self) -> Option<String> {
        auth::load(self.slug).map(|credentials| credentials.server)
    }

    fn account_name(&self) -> Option<String> {
        auth::load(self.slug).map(|credentials| credentials.username)
    }

    /// The configured server's host, since a self-hosted library has no address in common with
    /// anyone else's.
    fn reach(&self) -> Option<String> {
        let server = auth::load(self.slug)?.server;
        let host = server
            .split_once("://")
            .map_or(server.as_str(), |(_, rest)| rest);
        let host = host.split(['/', ':', '?']).next()?;
        (!host.is_empty()).then(|| host.to_owned())
    }

    async fn restore(&self) -> Result<Option<ProviderSession>> {
        Self::restore_stored(self.slug).await
    }

    async fn sign_in(
        &self,
        method: SignIn,
        _prompt: music::PromptSink,
        _input: music::InputSource,
    ) -> Result<ProviderSession> {
        let SignIn::Credentials {
            server,
            username,
            password,
        } = method
        else {
            anyhow::bail!("navidrome signs in with a server address, username and password")
        };
        if username.trim().is_empty() {
            anyhow::bail!("the navidrome username is empty");
        }
        if password.is_empty() {
            anyhow::bail!("the navidrome password is empty");
        }
        Self::connect(self.slug, server, username, password).await
    }

    fn sign_out(&self) {
        auth::forget(self.slug);
    }
}
