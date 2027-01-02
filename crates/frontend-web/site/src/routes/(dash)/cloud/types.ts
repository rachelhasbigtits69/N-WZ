// What the cloud pages share: `Entry`, one file or folder, and `Step`, one folder of the path to it.

export interface Entry { name: string; id: string; folder: boolean; size: number | null }
export type Step = [name: string, id: string];
