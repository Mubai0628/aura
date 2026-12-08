CREATE VIRTUAL TABLE memory_fts USING fts5(relative_path, title, body, short_terms, eligibility, tokenize='trigram');
CREATE VIRTUAL TABLE memory_fts_vocab USING fts5vocab(memory_fts,'instance');
