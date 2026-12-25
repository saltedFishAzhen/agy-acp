export type ModelAccessMode = 'all' | 'allow' | 'deny';

export interface ModelAccessRule {
    mode: ModelAccessMode;
    patterns?: string[];
}
