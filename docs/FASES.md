# Fases da versão 2.0

| Fase | Situação | Como foi conferida |
|---|---|---|
| 1. Auditoria e arquitetura | Pronta | [ARQUITETURA.md](ARQUITETURA.md); as 8 estruturas do motor KERF continuam renderizando |
| 2. Agente e Model Router | Pronta | Conversa real com o Gemma 4 no computador; Claude e OpenCode Go contra servidores de teste |
| 3. Canais | Pronta | Canal criado e usado de ponta a ponta; o agente não lê outro canal |
| 4. Engenharia reversa | Pronta | 5 Shorts reais; cores, inserts e cortes conferidos quadro a quadro |
| 5. Skill Factory | Pronta | Duas Skills geradas, testadas e aprovadas; segunda versão criada e colocada em uso |
| 6. Clip Intelligence | Pronta | Podcast real de 6 min 30 s, com IA local |
| 7. Editing Intelligence | Pronta | Dois clipes reais com a Skill do canal |
| 8. Quality Control e aprendizado | Pronta | Inspeção dos clipes reais; propostas de Skill em testes automáticos |

## Pendências

- **Teste com um podcast de uma hora.** O teste real usou 6 min 30 s.
- **Contas reais** do Claude e do OpenCode Go, dentro do app instalado.
- **Brave, Google, Pexels, Reddit e X** com chaves reais. A leitura das respostas está testada com exemplos.
- **Execução de scripts pelo agente.** Ficou de fora por segurança; o agente usa só as ferramentas do app.
- **Identificar trilha e efeitos sonoros** das referências. O app mede volume e silêncio, e diz que não ouviu.
- **IA local na placa de vídeo.** O pacote usa o processador; quem tem uma placa boa pode usar o Ollama.
