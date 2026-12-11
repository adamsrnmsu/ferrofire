import type { Locator, Page } from "@playwright/test";
export const views: { id: string; name: string; open(page: Page): Promise<void>; crops: { name: string; locator(page: Page): Locator }[] }[];
export function cleanup(page: Page): Promise<void>;
export function openRange(page: Page): Promise<void>;
