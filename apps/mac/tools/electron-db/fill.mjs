// Fictional rows for electron-db.mjs. The search rows go through the functions of the server.
export function fill({ db, vec, fts, vector, model, chunks }) {
  const run = (sql, ...values) => db.prepare(sql).run(...values);
  run(
    "INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('f1', 'Projeto Farol', 1, 1)",
  );
  const meetings = [
    ["m1", "Reunião do farol", "f1"],
    ["m2", "Lighthouse review", "f1"],
    ["m3", "Sem pasta", null],
  ];
  for (const [id, title, folder] of meetings) {
    run(
      "INSERT INTO meetings (id, title, status, created_at, folder_id) VALUES (?, ?, 'summarized', 1, ?)",
      id,
      title,
      folder,
    );
    for (let i = 0; i < 4; i++)
      run(
        "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES (?, ?, ?, ?, ?, ?, ?, 'done', ?)",
        `${id}-s${i}`,
        id,
        i % 2 ? "mic" : "system",
        i,
        i * 1000,
        i * 1000 + 900,
        `Fala ${i} sobre gravação`,
        `S${i % 2}`,
      );
  }
  const vectors = [];
  const texts = [];
  for (let n = 1; n <= chunks; n++) {
    const [meetingId, title, folder] = meetings[n % meetings.length];
    run(
      "INSERT INTO meeting_chunks (id, meeting_id, ordinal, segment_ids, char_start, token_estimate, text_hash, model_id, created_at) VALUES (?, ?, ?, ?, 0, 10, ?, ?, 1)",
      n,
      meetingId,
      n,
      JSON.stringify([`${meetingId}-s0`]),
      `hash-${n}`,
      model,
    );
    vectors.push({
      chunkId: n,
      folderKey: folder ?? "",
      vector: vector(n),
      meetingId,
      modelId: model,
    });
    // One word that only chunk 7 has, with accents for the tokenizer.
    texts.push({
      id: n,
      text: n === 7 ? "A decisão da gravação girafa" : `Trecho comum ${n}`,
      title,
    });
  }
  vec.insertVectors(db, vectors);
  fts.ftsUpsertChunks(db, texts);
  for (const term of ["Openstyle", "farol"])
    run("INSERT INTO vocabulary (term) VALUES (?)", term);
  for (const text of ["transcrição do girassol", "a second dictation"])
    run(
      "INSERT INTO transcription_history (raw_text, cleaned_text, voice_provider, voice_model) VALUES (?, ?, 'local', 'fictional')",
      text,
      text,
    );
}
