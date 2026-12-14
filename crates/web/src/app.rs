use leptos::prelude::*;
use leptos_meta::{MetaTags, Stylesheet, Title, provide_meta_context};
use leptos_router::components::{A, Route, Router, Routes};
use leptos_router::path;

use crate::pages::chat::ChatPage;
use crate::pages::explore::ExplorePage;
use crate::pages::multi::MultiPage;
use crate::pages::prefs::PrefsPage;
use crate::pages::search::SearchPage;
use crate::pages::trip::TripPage;
use crate::pages::trips::TripsPage;

const FONTS: &str = "https://fonts.googleapis.com/css2?family=Inter+Tight:wght@400..800&family=JetBrains+Mono:wght@400;500&display=swap";

pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1" />
                <meta name="color-scheme" content="light dark" />
                <meta name="theme-color" content="#f386a1" />
                <link rel="icon" href="/favicon.ico" sizes="48x48" />
                <link rel="icon" href="/favicon.svg" type="image/svg+xml" />
                <link rel="apple-touch-icon" href="/apple-touch-icon.png" />
                <link rel="preconnect" href="https://fonts.googleapis.com" />
                <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="" />
                <link rel="stylesheet" href=FONTS />
                <AutoReload options=options.clone() />
                <HydrationScripts options />
                <MetaTags />
            </head>
            <body>
                <App />
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    view! {
        <Stylesheet id="leptos" href="/pkg/flinder.css" />
        <Title text="flinder" />
        <Router>
            <header class="site-header">
                <a class="brand" href="/">"flinder"<span class="brand-tag">{concat!("local · v", env!("CARGO_PKG_VERSION"))}</span></a>
                <nav class="site-nav">
                    <A href="/" exact=true>"Trips"</A>
                    <A href="/search">"Search"</A>
                    <A href="/multi">"Multi-city"</A>
                    <A href="/explore">"Explore"</A>
                    <A href="/prefs">"Prefs"</A>
                    <A href="/chat">"Chat"</A>
                </nav>
            </header>
            <main class="page">
                <Routes fallback=|| view! { <p class="empty">"Page not found."</p> }>
                    <Route path=path!("/") view=TripsPage />
                    <Route path=path!("/trips/:id") view=TripPage />
                    <Route path=path!("/search") view=SearchPage />
                    <Route path=path!("/multi") view=MultiPage />
                    <Route path=path!("/explore") view=ExplorePage />
                    <Route path=path!("/prefs") view=PrefsPage />
                    <Route path=path!("/chat") view=ChatPage />
                </Routes>
            </main>
        </Router>
    }
}
