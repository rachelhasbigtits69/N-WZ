// What the plugins page reads: `Plugin`, one installed, `Ask`, what it asks for in a `Card`, `Entry`, one of the
// marketplace, and `Setting`, one of a plugin's own.

export type State = 'Unapproved' | 'Disabled' | 'Enabled' | { Failed: string };
export interface Plugin { name: string; version: string; description: string; state: State }
export interface Ask { permission: string; words: string; granted: boolean }
export interface Card { name: string; version: string; asks: Ask[] }
export interface Entry { id: string; name: string; version: string; description: string; installed: boolean }
export interface Setting {
    key: string; description: string; value: string | null; default: string | null; secret: boolean; choices: string[];
}
