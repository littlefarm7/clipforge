# ClipForge

**Aprende como os canais de cortes trabalham e corta os seus vídeos do mesmo jeito. Open source, em Rust, roda no seu computador.**

O ClipForge estuda cortes de referência, transforma o que aprendeu em **Skills** do seu canal (como escolher
e como editar) e usa essas Skills em vídeos novos. Quem corta, enquadra, legenda e renderiza é o motor
**KERF**, que já fazia parte do projeto.

## Downloads

Baixe a versão mais recente em **[Releases](https://github.com/littlefarm7/clipforge/releases)**.

| Sistema | Arquivo |
|---|---|
| Linux x86_64 (LMDE, Mint, Ubuntu, Debian, Fedora…) | `ClipForge-<versão>-x86_64.AppImage` |
| Windows 10/11 64 bits | `ClipForge-<versão>-windows-x64.zip` |
| macOS com chip Apple (M1–M4) | `ClipForge-<versão>-macos-arm64.zip` |
| macOS com processador Intel | `ClipForge-<versão>-macos-x64.zip` |

No macOS, o app requer a versão 12 ou mais nova. A IA local precisa do macOS 13.3 ou mais novo.

### Linux
```bash
chmod +x ClipForge-*-x86_64.AppImage
./ClipForge-*-x86_64.AppImage
```

### Windows
1. Extraia o `.zip` para uma pasta.
2. Abra o `ClipForge.exe`.
3. Se o Windows mostrar um aviso, clique em **Mais informações → Executar assim mesmo**.

### macOS
1. Extraia o `.zip` e mova o `ClipForge.app` para **Aplicativos**.
2. Libere o app uma vez no Terminal:
   ```bash
   xattr -dr com.apple.quarantine /Applications/ClipForge.app
   ```
3. Abra o ClipForge.

O app não tem janela própria. A interface abre no navegador em `http://127.0.0.1:7861`. Para fechar, use o botão **Sair** na página.

## Como funciona

### Com canal: o agente aprende o estilo

1. **Crie um canal** com nicho, público, formato e identidade visual.
2. **Adicione de 5 a 10 cortes de referência** (link ou arquivo). O app mede cortes, rostos, ritmo e
   volume, transcreve a fala, olha os quadros e estuda o gancho, a narrativa e o final de cada um.
3. **Crie o molde.** Saem dois Blueprints: o *editorial* (como os momentos são escolhidos) e o *de edição*
   (legendas, cortes, zooms, inserts, volume). O que foi medido, contado e interpretado aparece separado,
   e o que não pôde ser analisado é dito.
4. **Aprove as Skills.** Elas são geradas dos Blueprints, com versões, validação e testes. Você pode editar,
   testar, restaurar e tornar global.
5. **Adicione um vídeo longo.** O agente entende a conversa inteira, levanta candidatos, relê cada um com o
   que veio antes e depois, dá notas em 9 critérios e evita assuntos repetidos.
6. **Revise.** Assista a cada trecho antes de renderizar; aprove, rejeite com um motivo ou ajuste o tempo.
7. **Produza.** O diretor de edição escreve a timeline com as regras da Skill, pesquisa os inserts, o motor
   renderiza e a inspeção confere o arquivo pronto.
8. **O canal aprende.** Suas correções entram nas próximas escolhas e podem virar uma versão nova da Skill,
   que só vale depois da sua aprovação.

O **assistente** faz tudo isso conversando, com as mesmas funções da tela, e pede autorização antes de agir.

### Corte rápido: sem canal

Cole um link, escolha um dos 8 estilos do motor KERF e receba os clipes prontos.

### Inteligência artificial

Escolha em **Modelos de IA**. As Skills funcionam com qualquer uma:

| IA | O que precisa |
|---|---|
| **No computador** | Nada. O app olha a memória, o processador e o disco, baixa o conjunto ideal com um clique e marca cada modelo aberto como "roda bem", "roda devagar" ou "não roda neste PC" |
| **Claude (assinatura)** | O [Claude Code](https://code.claude.com/docs) instalado. O login é feito nele; o ClipForge não vê sua senha |
| **OpenCode Go** | Sua assinatura. Você confirma um código no site do OpenCode |
| **Ollama, Groq, Gemini, OpenRouter…** | O endereço e, se houver, a chave |
| **Grátis na nuvem** | Nada, mas responde uma vez a cada 45 segundos |

### Inserts

Se o estilo do canal usa inserts, o agente pesquisa a imagem ou a cena certa para cada fala: na pasta
`assets` do canal, na Wikipédia, no Wikimedia Commons e no Openverse, sem chave; e no Brave, Google, Pexels,
Reddit e X com a sua chave da API oficial. O clipe mostra a origem e a licença de cada insert. **Confira os
direitos antes de publicar.**

### Estruturas de edição do motor KERF

| Estrutura | Para que serve | O que a edição faz |
|---|---|---|
| **Clássico** | Qualquer vídeo | Segue quem fala, junta duas pessoas ou divide a tela; legenda karaokê |
| **Podcast Turbo** | Podcasts e entrevistas | Remove pausas, muletas ("ahn", "hum") e gaguejadas; a câmera chega em quem vai falar junto com a voz; reação depois das frases fortes; falas longas viram planos com zoom alternado; whoosh nos zooms; termina na risada; legenda em frases com uma cor por pessoa; palavrões censurados (c4r4lh0) |
| **Conversa** | Bate-papo e humor | Mantém as pausas, segura a câmera em quem ri, legenda de frase inteira alinhada à esquerda |
| **React Dividido** | Lives com webcam | Acha a caixa da webcam, coloca em cima; jogo embaixo; título fixo na emenda; karaokê de 2–3 palavras |
| **React Destaque** | Lives com reações | Fundo desfocado, jogo numa faixa; webcam grande na fala e janelinha na ação; título nos 3 primeiros segundos; uma palavra gigante por vez |
| **Cinemático** | Séries, filmes, esquetes | Close no rosto, cor tratada (contraste, vinheta, nitidez), legenda empilhada ao lado do rosto com palavras-chave em azul |
| **Meme** | Momentos engraçados curtos | A IA escreve o texto do meme; caixa branca em cima e o vídeo embaixo |
| **Top Momentos** | Compilações | Junta vários momentos, título fixo, lista numerada digitada, tela preta entre momentos |

**Quem fala fica na tela:** o motor detecta os rostos com o YuNet, compara o movimento dos lábios com a voz
e corta seco de rosto em rosto. Num podcast real com duas pessoas no mesmo plano, acertou quem falava em
97,5% do tempo.

Nada sai do seu computador, a não ser que você escolha uma IA na nuvem ou uma fonte de inserts da internet.

## Primeiro uso

1. Abra o ClipForge e vá em **Modelos de IA**.
2. Clique em **Preparar a IA ideal para este PC**, ou entre com a conta Claude ou OpenCode Go.
3. Em **Canais**, crie o seu canal e adicione as referências.

Se só quiser cortar um vídeo, use **Corte rápido**.

### Onde ficam os dados

| Sistema | Pasta |
|---|---|
| Linux | `~/.local/share/clipforge` |
| Windows | `%APPDATA%\clipforge` |
| macOS | `~/Library/Application Support/clipforge` |

Quem usava o KERF não perde nada: na primeira vez, o ClipForge move as pastas dele (projetos, modelos,
músicas e ajustes) para as novas. Os projetos antigos aparecem em **Corte rápido**.

Para testar uma estrutura sem a interface:
```bash
clipforge --estrutura VIDEO TRANSCRICAO.json ESTRUTURA INICIO FIM PASTA [MOMENTOS.json]
```

## Compilar

Para rodar em modo de desenvolvimento, com `ffmpeg` e `yt-dlp` instalados no sistema:
```bash
cargo run --release
```

Para gerar os pacotes das 3 plataformas a partir de um Linux x86_64:
```bash
pip install ziglang==0.13.0
cargo install cargo-zigbuild
cargo install apple-codesign --bin rcodesign   # opcional, assina os binários do macOS
./packaging/build-all.sh                        # ou: ./packaging/build-all.sh linux
```

Ao enviar uma tag `v*` para o GitHub, o workflow `.github/workflows/release.yml` compila tudo e publica a Release.

## Estrutura

| Arquivo | Função |
|---|---|
| `src/main.rs` | Servidor web (axum) e rotas da API |
| `src/pipeline.rs` | Fila e fluxo: baixar → transcrever → analisar → renderizar |
| `src/transcribe.rs` | whisper.cpp local e API de transcrição |
| `src/highlights.rs` | Seleção de trechos e títulos com IA ou heurística |
| `src/llm.rs` | Model Router: Claude, OpenCode Go, APIs compatíveis e llama-server local |
| `src/structures.rs` | Catálogo das estruturas de edição e das opções de cada uma |
| `src/channels.rs`, `src/reveng.rs` | Canais, referências, medidas e Blueprints |
| `src/skills.rs`, `src/learn.rs` | Skill Factory (versões, validação, testes) e aprendizado com as correções |
| `src/intel.rs` | Seleção contextual: assuntos, candidatos, revisão, notas e diversificação |
| `src/director.rs`, `src/inserts.rs` | Timeline de efeitos com as regras da Skill e pesquisa de inserts |
| `src/inspect.rs` | Inspeção do clipe pronto |
| `src/agent.rs`, `src/ops.rs`, `src/api.rs` | Agente, operações e rotas |
| `src/accounts.rs`, `src/hardware.rs` | Login do Claude e do OpenCode Go; o que roda neste computador |
| `src/yunet.rs` | Detector de rostos YuNet (marca olhos e boca) |
| `src/edit.rs` | Motor das estruturas: trechos sem pausas, planos, zoom, layouts de live, música e volume |
| `src/captions.rs` | Legendas de cada estrutura (frase colorida, karaokê, palavra gigante, empilhada, meme, lista) |
| `src/render.rs` | Estrutura Clássico: ffmpeg, recortes e legendas karaokê |
| `src/face.rs` | Rostos, quem está falando e caminho suave da câmera |
| `src/models.rs` | Catálogo e download de modelos |
| `src/paths.rs` | Pastas de dados e localização das ferramentas em cada sistema |
| `assets/` | Interface (HTML, CSS e JavaScript, embutida no programa) |
| `packaging/` | Scripts e arquivos dos pacotes (AppImage, Windows, macOS) |

## Contribuir

A arquitetura e os contratos entre os módulos estão em [docs/ARQUITETURA.md](docs/ARQUITETURA.md). Veja também [CONTRIBUTING.md](CONTRIBUTING.md). Os componentes de terceiros incluídos nos pacotes e as licenças deles estão em [THIRD_PARTY.md](THIRD_PARTY.md).
