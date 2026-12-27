// The build exports these same names for address entry and session restore.
export const signatures = ["signature", "sig", "x-amz-signature", "x-goog-signature"] as const

export const trackers = [
  "utm_source",
  "utm_medium",
  "utm_campaign",
  "utm_term",
  "utm_content",
  "utm_id",
  "gclid",
  "dclid",
  "fbclid",
  "msclkid",
  "ttclid",
  "twclid",
  "gbraid",
  "wbraid",
  "mc_eid",
  "mc_cid",
] as const

export const titleBinding = "consoleTitleChanged"

export const youtubeHosts = [
  "youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com",
  "youtube-nocookie.com", "www.youtube-nocookie.com",
] as const
export const youtubeShortHosts = ["youtu.be", "www.youtu.be"] as const
export const youtubePaths = ["shorts", "live", "embed", "v"] as const
export const youtubeFields = ["si", "feature"] as const
export const youtubeFeature = "feature=shared"
