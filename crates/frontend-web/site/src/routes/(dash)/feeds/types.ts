// What the feeds page reads: `Feed`, one subscription, `Listing`, a page of them, and `Item`, one entry of a feed.

export interface Feed { title: string; mine: boolean; paused: boolean; last: string | null; command: string | null }
export interface Listing { feeds: Feed[]; total: number; scheduler: { running: boolean; chat: boolean } | null }
export interface Item { name: string; size: number | null; link: string }
