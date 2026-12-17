//! Background web & local integration services for Fase 3 widgets:
//! - Currency exchange rates (keyless public Open ER-API)
//! - Google Calendar OAuth 2.0 + PKCE (DPAPI-sealed refresh token, zero CASA audit)
//! - Gmail IMAP over native Windows TLS + Windows Notifications fallback (DPAPI-sealed App Password)

pub mod currency;
pub mod gmail;
pub mod google_calendar;
