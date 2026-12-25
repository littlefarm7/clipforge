# Arquitetura do ClipForge

O motor KERF (Rust + FFmpeg) corta, enquadra, legenda e renderiza. Em volta dele, a camada de
inteligência estuda canais, guarda o que aprendeu em Skills e decide o que o motor executa.

```
interface (assets/)  ──►  api.rs, main.rs  ──►  ops.rs  ◄──  agent.rs
                                                  │
        channels.rs ── reveng.rs ── skills.rs ── intel.rs ── director.rs ── inserts.rs
                                                  │
                             pipeline.rs (fila) ──► motor KERF ──► inspect.rs ──► learn.rs
```

## Auditoria: o que já existia e foi mantido

| Módulo | Função |
|---|---|
| `render.rs`, `edit.rs`, `captions.rs`, `structures.rs` | Motor KERF: 8 estruturas de edição, cortes, legendas ASS, música com ducking |
| `face.rs`, `yunet.rs` | Rostos (YuNet), quem fala (boca + voz), câmera |
| `transcribe.rs` | whisper.cpp ou API |
| `highlights.rs` | Seleção do corte rápido e reserva sem IA |
| `llm.rs`, `models.rs` | llama.cpp embutido, APIs compatíveis, catálogo de modelos |
| `pipeline.rs`, `state.rs` | Fila e projetos |

## Contratos entre módulos

1. **`ops.rs` é a única porta.** A interface e o agente chamam as mesmas funções; não há regra de
   negócio nas rotas nem nas ferramentas do agente.
2. **Medido, contado e interpretado ficam separados.** `Measured` é calculado pelo app. `Seen`
   descreve quadro a quadro, e quem conta as frequências é o app. `Study` é a leitura do modelo. O
   que não foi analisado vai para `gaps` e aparece na tela.
3. **A IA propõe, o app calcula.** O modelo dá notas de 0 a 10 por critério; a nota final usa os
   pesos da Skill. Os limites do corte passam por `intel::repair`, que não corta a pergunta que
   gerou a resposta nem para no meio de uma frase.
4. **O modelo nunca escreve código.** O diretor devolve uma timeline JSON com três operações
   (`punch`, `text`, `ref`). `director::validate` confere tempos, tetos e nomes de arquivo.
5. **Skill = parâmetros executáveis + instruções + exemplos + origem de cada parâmetro.** Uma versão
   não muda depois de criada; a impressão digital é conferida a cada uso.
6. **Nada entra em uso sem aprovação.** O molde, as edições e as propostas do aprendizado viram
   versões à espera da pessoa.
7. **Um canal não enxerga outro.** Toda função recebe o canal e monta o caminho a partir dele; o
   agente, dentro de um canal, só acessa aquele.

## Model Router (`llm.rs`, `accounts.rs`)

| Provedor | Como conecta |
|---|---|
| Claude (assinatura) | Executa o Claude Code oficial instalado pela pessoa (`claude -p`), sem ferramentas nem arquivos. O login é o dele (`claude auth login`). O app não lê nem guarda a credencial |
| OpenCode Go | Login por código no navegador (fluxo de dispositivo do Console) ou chave do Console. Endereço oficial do plano, com nome do app e identificador de sessão |
| Computador | llama.cpp embutido com modelos GGUF; Gemma 4 E4B também vê imagens |
| Ollama, Groq, outras | Qualquer API compatível com OpenAI |
| Grátis na nuvem | Pollinations, sem chave |

Se o provedor falha, a IA do computador assume, quando instalada. Os modelos grátis do OpenCode não
são usados: a [documentação oficial](https://opencode.ai/docs/console/harnesses/) diz que só funcionam
dentro do OpenCode.

## Agente (`agent.rs`)

Um agente só, com 24 ferramentas nativas. O protocolo é um JSON por passo, executado no próprio app,
então não depende de MCP nem do formato de ferramentas de um provedor. Conversa, memória e plano ficam
na pasta do canal. Ler é livre; agir pede autorização (ou não, nas Configurações); baixar da internet e
trocar a Skill em uso sempre pedem.

## Seleção (`intel.rs`)

1. Lê a conversa inteira em blocos e mapeia os assuntos.
2. Levanta candidatos, com folga.
3. Relê cada um com 75 s antes e 60 s depois, e corrige começo e fim.
4. Dá notas em 9 critérios.
5. Tira sobreposições e desconta assuntos repetidos.

A nota é a opinião de um modelo sobre critérios editoriais, não uma previsão de visualizações.

## Inserts (`inserts.rs`)

A Skill de edição diz se o estilo usa inserts, quantos por minuto e se entram por cima ou em tela
cheia. O agente descreve o que mostrar, pesquisa em todas as fontes ao mesmo tempo, escolhe pela fala e
baixa. Sem opção que sirva, não há insert.

| Fonte | Chave |
|---|---|
| Pasta `assets/` do canal, Wikipédia, Wikimedia Commons, Openverse | Não precisa |
| Brave, Google, Pexels, Reddit, X | Da pessoa, na API oficial de cada um |

Cada insert guarda origem, autor e licença. O que não tem licença livre declarada aparece marcado.

## Inspeção (`inspect.rs`)

Abre o arquivo pronto e mede: tamanho, som, tela preta, imagem parada, volume, pico, texto encostado na
borda (desenhado pelo próprio libass), rosto cortado, planos curtos demais, ritmo contra as referências
e inserts ausentes. Um problema com conserto conhecido faz o app gerar o clipe de novo, uma vez.

## Aprendizado (`learn.rs`)

Aprovações, rejeições com motivo, ajustes de tempo e efeitos removidos vão para
`history/history.jsonl` e entram nos pedidos seguintes. Três casos parecidos bastam para propor uma
versão nova da Skill, que a pessoa aprova ou não.

## Pastas

```
clipforge/
├── channels/<canal>/
│   ├── channel.json   identity/   assets/   notes/
│   ├── references/<id>/     vídeo, quadros, transcript.json, measurements.json
│   ├── blueprints/          editorial-v1.json/.md, editing-v1.json/.md
│   ├── skills/<id>/         state.json, v1/skill.json, v1/SKILL.md
│   ├── projects/<id>/       source.*, transcript.json, topics.json, candidates.json,
│   │                        clip_01.mp4, clips/clip_01/v1/{clip.mp4,clip.json}
│   └── history/             history.jsonl, chat.json
├── global/skills   global/agent
├── projects/                cortes rápidos, fora de canais
└── models   bin   music   fonts
```

**Sem SQLite, de propósito.** O app já guardava tudo em JSON por projeto, cada canal é pequeno e uma
pasta pode ser copiada para outro computador e continuar funcionando. Se a quantidade de projetos pedir
buscas, um índice pode ser acrescentado sem mudar as pastas.

## Segurança

- O servidor só escuta em 127.0.0.1 e recusa pedidos com `Host` ou `Origin` de fora.
- As chaves ficam em `config.json`, na pasta da pessoa; o login do OpenCode, em um arquivo com permissão
  só do dono.
- Textos da internet entram nos pedidos como dados, com instrução para não obedecer a eles.
- O agente só grava em `notes/`. Não executa scripts.

## O que veio do Vortex Studio

O fluxo de login do OpenCode Go e a forma de executar o Claude Code foram adaptados. Medido separado de
interpretado, molde como Skill e versões com impressão digital seguem as mesmas ideias. O código é
próprio porque o Vortex usa Tauri, SQLite e um SDK que o motor KERF não precisa.
