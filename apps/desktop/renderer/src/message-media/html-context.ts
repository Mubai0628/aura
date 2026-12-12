import { createContext } from 'react';

export const HtmlPreviewMode = createContext<'off' | 'streaming' | 'ready'>('off');

// Only a complete standalone page is eligible. Ordinary raw tags are still
// rendered as text by the Markdown host.
export function isHtmlDocument(text: string) {
  return (
    /^\s*(?:<!doctype\s+html\s*>\s*)?<html(?:\s|>)/iu.test(text) && /<\/html>\s*$/iu.test(text)
  );
}
