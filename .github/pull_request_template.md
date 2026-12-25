<!--
Título de la PR: tiene que seguir Conventional Commits, porque al fusionar
con squash se convierte en el commit de master y decide la próxima versión.

  feat: …    función nueva        → sube la versión menor
  fix: …     corrección           → sube el parche
  docs: / ci: / chore: / refactor: / test: …  → no publica versión

Ejemplo: «fix: no perder la cola de descargas al reiniciar»
-->

## Qué cambia

## Por qué

## Cómo se ha probado

- [ ] `cargo fmt`, `cargo clippy -D warnings` y `cargo test` pasan
- [ ] Si toca la interfaz: `npx oxlint src` y `npm run build` pasan
- [ ] Si toca la seguridad (red, disco, cifrado): hay un test que lo demuestra
