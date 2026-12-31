//! The `pt-BR` catalog.
//!
//! Brazilian Portuguese, neutral software register. This exhaustive `match`
//! mirrors [`crate::en_us`] arm for arm and in the same order, so a key added
//! to the catalog fails `cargo check` here until it has Portuguese text.
//! Identifiers, keycaps, product names and on-disk tokens stay as written; see
//! `docs/i18n.md` §5.8.
//!
//! The vocabulary is pt-BR, not pt-PT: `tela`, `arquivo`, `usuário`,
//! `configurações`, `salvar`, `excluir`, `senha`, `celular`. `arquivo` means
//! "file"; the archive feature is `arquivar`/`arquivados`, never `arquivo`.
//!
//! The copy is reviewed by a native or fluent speaker before release. The
//! choices that need care are recorded in `tests/portuguese.rs` (the invariant
//! allowlist) and in the pull request's terminology notes.

use crate::key::Key;

/// Pick the macOS or other-platform wording without adding branches to [`text`].
fn pick(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

/// The Brazilian Portuguese text for `key`.
///
/// Private: callers go through [`crate::t`] or [`crate::t_in`], which pick the
/// language. Keeping every catalog behind those functions is what makes a
/// second language a change to this crate rather than to call sites.
pub(crate) fn text(key: Key) -> &'static str {
    match key {
        Key::AddCard => "Adicionar cartão",
        Key::Archive => "Arquivar",
        Key::Today => "Hoje",
        Key::OverLimit => "Acima do limite",
        Key::KeyboardShortcuts => "Atalhos de teclado",
        Key::Close => "Fechar",
        Key::Save => "Salvar",
        Key::Cancel => "Cancelar",
        Key::Clear => "Limpar",
        Key::LinkedNote => "Nota vinculada",
        Key::NoBoards => "Ainda não há quadros neste cofre",
        Key::HelpLastLogLines => "últimas linhas do registro:",
        Key::HelpGroupNavigation => "Navegação",
        Key::HelpNavFocusSearch => "Focar a busca",
        Key::HelpNavMoveHighlightedResult => "Mover o resultado destacado",
        Key::HelpNavOpenHighlightedResult => "Abrir o resultado destacado",
        Key::HelpNavBackInNoteHistory => "Voltar no histórico de notas",
        Key::HelpNavForwardInNoteHistory => "Avançar no histórico de notas",
        Key::HelpNavWriteReadGraphBoardKanban => "Escrita / Leitura / Gráfico / Quadro / Kanban",
        Key::HelpNavFocusMode => "Modo de foco: ocultar a interface e centralizar o cursor",
        Key::HelpNavCloseOutermostLayer => "Fechar a camada mais externa",
        Key::HelpNavOpenCommandPalette => "Abrir a paleta de comandos",
        Key::HelpGroupEdit => "Edição",
        Key::HelpEditFindInOpenNote => "Buscar na nota aberta",
        Key::HelpEditFindInBoard => "Buscar no quadro",
        Key::HelpEditHideCardsByTextTagDateOrState => {
            "Ocultar cartões por texto, etiqueta, data ou estado"
        }
        Key::HelpEditPerBoardOverrides => "Substituições por quadro, uma chave de cada vez",
        Key::HelpEditInsertWikilink => "Inserir um link wiki",
        Key::HelpEditNewNote => "Nova nota",
        Key::HelpEditImportDocument => "Importar um documento como nota",
        Key::HelpEditSaveNow => "Salvar agora (o salvamento automático está ativo)",
        Key::HelpEditToggleWriteRead => "Alternar escrita / leitura",
        Key::HelpEditWikilinkCompletion => "Autocompletar de links wiki",
        Key::HelpEditVaultTagCompletion => "Autocompletar de etiquetas do cofre",
        Key::HelpEditIndentFourSpaces => "Recuar quatro espaços",
        Key::HelpEditPasteRichText => {
            "Texto rico vira Markdown; uma URL sobre uma seleção vira link"
        }
        Key::HelpEditRenameSelectedNote => "Renomear a nota selecionada (no Quadro: o quadro)",
        Key::HelpEditDeleteSelectedNote => "Excluir a nota selecionada",
        Key::HelpEditInsertDate => "Inserir a data de hoje",
        Key::HelpEditInsertTime => "Inserir a hora atual",
        Key::HelpGroupKanban => "Kanban",
        Key::HelpKanbanMoveThroughControls => "Navegar pelos controles do quadro",
        Key::HelpKanbanMoveBetweenLaneCards => "Navegar entre os cartões da coluna em foco",
        Key::HelpKanbanMoveSelectionAcrossLanes => "Mover a seleção entre as colunas",
        Key::HelpKanbanToggleCardDone => "Alternar a marcação de concluído do cartão selecionado",
        Key::HelpKanbanMoveSelectedCard => "Mover o cartão selecionado",
        Key::HelpKanbanMoveCardToEdgeOrLane => "Mover para cima, para baixo ou para outra coluna",
        Key::HelpKanbanOpenCardMenu => "Abrir o menu do cartão em foco",
        Key::HelpKanbanEditCard => "Editar o cartão",
        Key::HelpKanbanCloseMenuOrConfirmation => {
            "Fechar o menu, a confirmação ou a barra de conflito"
        }
        Key::HelpGroupGraph => "Gráfico",
        Key::HelpGraphToggleGraph => "Alternar gráfico",
        Key::HelpGraphToggleGlobalLocal => "Alternar global / local",
        Key::HelpGraphMoveFocusRing => "Mover o anel de foco",
        Key::HelpGraphOpenFocusedNote => "Abrir a nota em foco",
        Key::HelpGraphZoomInOut => "Aproximar / afastar",
        Key::HelpGraphFitVisibleNodes => "Ajustar os nós visíveis",
        Key::HelpGraphToggleIsolate => "Alternar isolamento",
        Key::HelpGraphLeaveGraph => "Sair do gráfico",
        Key::HelpGroupBoard => "Quadro",
        Key::HelpBoardPanWithDrag => "Deslocar o quadro (ou arrastar com a mão)",
        Key::HelpBoardZoomAtPointer => "Aproximar ou afastar no ponteiro",
        Key::HelpBoardZoomAtCanvasCentre => "Aproximar / afastar no centro do quadro",
        Key::HelpBoardPanTheBoard => "Deslocar o quadro",
        Key::HelpBoardFitTheDrawing => "Ajustar o desenho",
        Key::HelpBoardShapeTools => {
            "Ferramenta de retângulo, losango, elipse, seta, linha ou traço livre"
        }
        Key::HelpBoardDrawShape => "Desenhar essa forma; a ferramenta continua selecionada",
        Key::HelpBoardPlaceText => "Posicionar texto e digitá-lo no local com um clique",
        Key::HelpBoardEditTextLabel => "Escrever ou editar o rótulo de texto",
        Key::HelpBoardDropTheTool => "Soltar a ferramenta (voltar a selecionar)",
        Key::HelpBoardSelectElementOrToggle => {
            "Selecionar um elemento ou adicioná-lo ou removê-lo da seleção"
        }
        Key::HelpBoardNudgeSelection => "Mover a seleção 1 unidade (Shift: 5)",
        Key::HelpBoardDeleteSelection => "Excluir a seleção",
        Key::HelpBoardSelectEveryElement => "Selecionar todos os elementos",
        Key::HelpBoardLinkToNote => {
            "Vincular os elementos selecionados a uma nota (vazio desfaz o vínculo)"
        }
        Key::HelpBoardOpenLinkedNote => "Abrir a nota vinculada do elemento selecionado",
        Key::HelpBoardOpenClickedLinkedNote => {
            "Abrir a nota vinculada do elemento clicado (um clique só seleciona)"
        }
        Key::HelpBoardUndoRedo => "Desfazer / refazer desenhos, movimentos e exclusões",
        Key::HelpBoardSaveDrawing => "Salvar o desenho do quadro",
        Key::HelpBoardEscapeClearsSelection => {
            "Limpar a seleção; senão, soltar a ferramenta; senão, sair do Quadro"
        }
        Key::HelpGroupSidebar => "Barra lateral",
        Key::HelpSidebarOpenThisHelp => "Abrir esta Ajuda",
        Key::HelpSidebarOpenHelpWhenNotTyping => "Abrir a Ajuda quando não estiver digitando",
        Key::HelpSidebarMoveBetweenPanes => "Navegar entre painéis",
        Key::HelpSidebarMoveThroughAList => "Percorrer uma lista",
        Key::HelpSidebarOpenFocusedRow => "Abrir a linha em foco",
        Key::HelpSidebarNoteAndFolderActions => "Ações de nota e de pasta",
        Key::HelpSidebarSettings => {
            "Configurações (cofres, tema, efeitos do gráfico, padrões do Kanban)"
        }
        Key::SettingsTabVaults => "Cofres",
        Key::SettingsTabEditor => "Editor",
        Key::SettingsTabAppearance => "Aparência",
        Key::SettingsTabGraph => "Gráfico",
        Key::SettingsTabSync => "Sincronização",
        Key::SettingsTabKanban => "Kanban",
        Key::SettingsVaultsOpenTitle => "Abrir um cofre",
        Key::SettingsVaultsOpenCaption => {
            "Cole o caminho de uma pasta ou crie um cofre novo em uma pasta nova."
        }
        Key::SettingsVaultsRecentTitle => "Cofres recentes",
        Key::SettingsVaultsRecentCaption => {
            "Cofres que você abriu recentemente, primeiro os mais recentes."
        }
        Key::SettingsVaultsRecentEmpty => "Ainda não há cofres recentes",
        Key::SettingsVaultsPathLabel => "Caminho da pasta do cofre",
        Key::SettingsVaultsPathHint => {
            "Cole o caminho de uma pasta; ~ expande para sua pasta pessoal."
        }
        Key::SettingsVaultsOpenAction => "Abrir cofre",
        Key::SettingsVaultsNewAction => "Novo cofre",
        Key::SettingsVaultsAndroidTitle => "Armazenamento do cofre no Android",
        Key::SettingsVaultsAndroidBody => {
            "Seus cofres pertencem ao Muninn e são privados. Eles não são pastas visíveis no aplicativo Arquivos e são excluídos quando você desinstala o aplicativo. Use as ações de exportar e importar das Configurações ou da paleta de comandos para copiar o cofre aberto para um arquivo de sua escolha e restaurá-lo depois."
        }
        Key::SettingsVaultsWebTitle => "Armazenamento do cofre neste navegador",
        Key::SettingsVaultsWebBody => {
            "Seu cofre fica no armazenamento privado deste navegador para este site. Ele não é uma pasta do seu sistema operacional. Exportar cofre cria uma cópia durável."
        }
        Key::SettingsVaultsWebName => "Cofre do navegador",
        Key::SettingsVaultsPrivateTitle => "Cofres neste telefone",
        Key::SettingsVaultsPrivateCaption => {
            "Cofres guardados dentro do Muninn. Toque em um para trocar; o aberto fica marcado. O cofre padrão fica sempre aqui como caminho de volta."
        }
        Key::SettingsVaultsPrivateDefault => "Cofre padrão",
        Key::SettingsVaultsPrivateCurrent => "Atual",
        Key::SettingsVaultsPrivateNewLabel => "Nome do novo cofre",
        Key::SettingsVaultsPrivateNewHint => {
            "A pasta fica dentro do Muninn. Letras, números, espaços e hífens são aceitos."
        }
        Key::SettingsVaultsPrivateNewAction => "Criar cofre",
        Key::SettingsVaultsSafTitle => "Cofres de pastas",
        Key::SettingsVaultsSafCaption => {
            "Pastas que você escolheu com o seletor de pastas do Android. O Muninn lê e grava os arquivos Markdown ali, e o Android mantém sua permissão entre reinicializações."
        }
        Key::SettingsVaultsSafOpenAction => "Abrir pasta",
        Key::SettingsVaultsSafRefresh => "Atualizar",
        Key::SettingsVaultsSafPicking => "Aguardando o seletor de pastas do Android.",
        Key::SettingsVaultsSafEmpty => "Nenhuma pasta escolhida ainda",
        Key::SettingsVaultsSafUntitled => "Pasta",
        Key::SettingsVaultsSafReadWrite => "Leitura e gravação",
        Key::SettingsVaultsSafReadOnly => "Somente leitura",
        Key::SettingsVaultsSafGrantLost => {
            "Permissão perdida. Escolha a pasta de novo para reconectar."
        }
        Key::SettingsVaultsSafReconnect => "Reconectar",
        Key::SettingsVaultsSafRemove => "Remover",
        Key::SettingsVaultsSafRemoveHint => {
            "Remover uma pasta apenas esquece a permissão do Android. Seus arquivos ficam onde estão."
        }
        Key::SettingsVaultsSafProviderDevice => "Armazenamento do aparelho",
        Key::SettingsVaultsSafProviderDownloads => "Downloads",
        Key::SettingsVaultsSafPickerFailed => "O seletor de pastas do Android não abriu.",
        Key::SettingsVaultsSafLoading => {
            "O Android ainda está carregando essa pasta. Tente de novo."
        }
        Key::SettingsVaultsSafGrantMissing => {
            "O Android não manteve a permissão para essa pasta. Escolha-a de novo."
        }
        Key::SettingsVaultsSafReconnectNeeded => {
            "O Muninn não tem mais permissão para essa pasta. Escolha-a de novo para reconectar."
        }
        Key::SettingsVaultsSafOpenFailed => "O Muninn não conseguiu abrir essa pasta.",
        Key::SettingsVaultsSafRefreshUnsaved => "Salve a nota aberta antes de atualizar a pasta.",
        Key::SettingsVaultsSafRestoreFailed => {
            "O Muninn não conseguiu reabrir seu cofre de pasta. Escolha a pasta de novo em Configurações, Cofres."
        }
        Key::SettingsVaultsSafAttachmentFailed => {
            "Nenhum aplicativo neste aparelho pode abrir esse anexo."
        }
        Key::SettingsEditorAutosaveTitle => "Atraso do salvamento automático",
        Key::SettingsEditorAutosaveCaption => {
            "Segundos de inatividade antes de salvar a nota aberta."
        }
        Key::SettingsEditorTemplateTitle => "Modelo de nota padrão",
        Key::SettingsEditorTemplateCaption => {
            "Markdown inserido no topo de cada nota nova. Deixe vazio para um título simples."
        }
        Key::SettingsEditorTemplateLabel => "Modelo de nota padrão",
        Key::SettingsEditorTemplatePlaceholder => "Markdown inserido no topo de cada nota nova",
        Key::SettingsEditorInsertTitle => "Inserção de data e hora",
        Key::SettingsEditorInsertCaption => {
            "Formatos e nomes usados por Inserir data e Inserir hora."
        }
        Key::SettingsEditorInsertDateFormatLabel => "Formato de data",
        Key::SettingsEditorInsertDateFormatHelp => {
            "Tokens: YYYY YY MMMM MMM MM M DD D Do dddd ddd dd d. [texto] é literal."
        }
        Key::SettingsEditorInsertTimeFormatLabel => "Formato de hora",
        Key::SettingsEditorInsertTimeFormatHelp => {
            "Tokens: HH H hh h mm m ss s A a. [texto] é literal."
        }
        Key::SettingsEditorWeekdayNamesLabel => "Nomes dos dias",
        Key::SettingsEditorWeekdayNamesHelp => {
            "Sete nomes, domingo primeiro, separados por vírgulas. Vazio usa o idioma do aplicativo."
        }
        Key::SettingsEditorWeekdayNamesPlaceholder => "domingo, segunda-feira, terça-feira",
        Key::SettingsEditorMonthNamesLabel => "Nomes dos meses",
        Key::SettingsEditorMonthNamesHelp => {
            "Doze nomes, janeiro primeiro, separados por vírgulas. Vazio usa o idioma do aplicativo."
        }
        Key::SettingsEditorMonthNamesPlaceholder => "janeiro, fevereiro, março",
        Key::SettingsAppearanceThemeTitle => "Tema",
        Key::SettingsAppearanceThemeFollowing => "Seguindo o tema do sistema Omarchy",
        Key::SettingsAppearanceAccentTitle => "Cor de destaque",
        Key::SettingsAppearanceAccentCaption => {
            "Escolha a cor de destaque de botões, anéis de foco e links. Cada opção mantém texto e ícones legíveis em todas as superfícies."
        }
        Key::SettingsAppearanceAccentBlue => "Azul",
        Key::SettingsAppearanceAccentEmerald => "Esmeralda",
        Key::SettingsAppearanceAccentAmber => "Âmbar",
        Key::SettingsAppearanceAccentRose => "Rosa",
        Key::SettingsAppearanceAccentViolet => "Violeta",
        Key::SettingsAppearanceLanguageTitle => "Idioma",
        Key::SettingsAppearanceLanguageCaption => {
            "A opção Sistema segue o idioma do seu sistema operacional e recorre ao inglês quando nenhum pacote de idioma corresponde."
        }
        Key::SettingsAppearanceLanguageSystem => "Sistema",
        Key::SettingsAppearanceDensityTitle => "Densidade",
        Key::SettingsAppearanceDensityCaption => {
            "Escolha quanto espaço a interface usa em cada modo."
        }
        Key::SettingsDensityCompact => "Compacta",
        Key::SettingsDensityComfortable => "Confortável",
        Key::SettingsDensitySpacious => "Espaçosa",
        Key::SettingsAppearanceUnavailable => "Ainda não disponível no macOS.",
        Key::SettingsAppearanceStateOn => "Ativado.",
        Key::SettingsAppearanceStateOff => "Desativado.",
        Key::SettingsAppearanceTrayTitle => "Ícone da bandeja do sistema",
        Key::SettingsAppearanceTrayCaption => {
            "Um ícone na bandeja com Mostrar Muninn, Nova nota, Sincronizar agora, o status da sincronização e Sair."
        }
        Key::SettingsAppearanceTrayShow => "Mostrar o ícone da bandeja",
        Key::SettingsAppearanceTrayStatusOn => {
            "Ativado. O Linux o mostra onde um serviço de bandeja está em execução; o GNOME precisa de uma extensão AppIndicator."
        }
        Key::SettingsAppearanceCloseToTrayTitle => "Fechar para a bandeja",
        Key::SettingsAppearanceCloseToTrayNeedsTray => {
            "Precisa do ícone da bandeja. Fechar a janela encerra o Muninn."
        }
        Key::SettingsAppearanceCloseToTrayOff => "Desativado. Fechar a janela encerra o Muninn.",
        Key::SettingsAppearanceCloseToTrayOn => {
            "Ativado. Fechar a janela mantém o Muninn na bandeja; Sair do Muninn por lá o encerra. Se nenhum serviço de bandeja mostrar o ícone, deixe esta opção desativada."
        }
        Key::SettingsAppearanceCloseToTrayNoIcon => {
            "Ativado, mas não há ícone na bandeja agora, então fechar a janela encerra o Muninn."
        }
        Key::SettingsAppearanceStartupTitle => "Inicialização e atalho",
        Key::SettingsAppearanceLoginTitle => "Iniciar o Muninn ao entrar",
        Key::SettingsAppearanceLoginOn => "Ativado. O Muninn abre quando você entra no sistema.",
        Key::SettingsAppearanceShortcutRegistering => "Registrando…",
        Key::SettingsAppearanceUpdateTitle => "Atualizações",
        Key::SettingsAppearanceUpdateCaption => {
            "O Muninn consulta o GitHub para saber se há uma versão estável mais recente. Nenhuma nota ou dado do cofre é enviado."
        }
        Key::SettingsAppearanceUpdateOff => {
            "Desativado. O Muninn não faz solicitações de atualização."
        }
        Key::SettingsAppearanceUpdateOn => {
            "Ativado. O Muninn consulta o GitHub uma vez por dia em busca de versões estáveis."
        }
        Key::SettingsGraphReduceMotionTitle => "Reduzir movimento",
        Key::SettingsGraphReduceMotionCaption => {
            "Congela o layout do gráfico, pula os deslocamentos de câmera e deixa estáticos os efeitos de ponteiro, seleção e gráfico. A opção Sistema segue a configuração do seu sistema operacional."
        }
        Key::SettingsGraphReduceMotionEnv => {
            "Ativado agora: MUNINN_REDUCED_MOTION está definida, o que substitui esta opção."
        }
        Key::SettingsGraphReduceMotionSystemOn => {
            "Ativado agora, seguindo a configuração do sistema."
        }
        Key::SettingsGraphReduceMotionSystemOff => {
            "Desativado agora, seguindo a configuração do sistema."
        }
        Key::SettingsGraphReduceMotionOn => "Ativado agora.",
        Key::SettingsGraphReduceMotionOff => "Desativado agora.",
        Key::SettingsGraphEffectsTitle => "Efeitos do gráfico",
        Key::SettingsGraphEffectsCaption => {
            "A mesma família de efeitos desenha a borda da seleção e as linhas que ela toca: Clássico mantém as linhas simples de sempre, Elétrico cria arcos nas duas e Desativado desenha linhas simples sem camadas de efeito. Reduzir movimento congela a opção escolhida."
        }
        Key::SettingsGraphIntensityTitle => "Intensidade do efeito",
        Key::SettingsGraphIntensityCaption => {
            "Escala os arcos de Elétrico e a queima ao excluir. Equilibrado é o visual original. Clássico não desenha arcos e Desativado não desenha nada, então a escolha de arcos só aparece com Elétrico; a queima continua escalando nos dois casos. Reduzir movimento também congela o resultado."
        }
        Key::SyncHeadingProvider => "Provedor de sincronização",
        Key::SyncHeadingProviderCaption => {
            "Somente sincronização manual com Sincronizar agora. Um provedor para este cofre. Desconectar remove as credenciais, não as notas."
        }
        Key::SyncProviderGithubName => "GitHub",
        Key::SyncProviderGithubDescription => {
            "GitHub selecionado. Use um repositório e uma branch dedicados, não o repositório do código do Muninn."
        }
        Key::SyncProviderDriveName => "Google Drive",
        Key::SyncProviderDriveShortName => "Drive",
        Key::SyncProviderDriveDescription => {
            "Google Drive selecionado. A sincronização mantém um histórico de commits gerenciado pelo aplicativo nos dados privados do Muninn no seu Drive, não em arquivos Markdown editáveis."
        }
        Key::SyncProviderDriveCaption => {
            "Mantido nos dados privados do Muninn no seu Drive, não em uma pasta visível. Use o mesmo nome de armazenamento em cada dispositivo."
        }
        Key::SyncProviderTailscaleName => "Tailscale",
        Key::SyncProviderTailscaleDescription => {
            "Tailscale selecionado. Um dispositivo hospeda um armazenamento de commits; os outros se conectam a ele pelo nome MagicDNS na sua tailnet."
        }
        Key::SyncFieldGithubOwner => "Proprietário do GitHub",
        Key::SyncFieldRepository => "Repositório",
        Key::SyncFieldBranch => "Branch",
        Key::SyncFieldPrefix => "Prefixo",
        Key::SyncFieldGithubClientId => "ID de cliente do GitHub (opcional)",
        Key::SyncFieldStoreName => "Nome do armazenamento",
        Key::SyncFieldGoogleClientId => "ID de cliente do Google (opcional)",
        Key::SyncFieldLoopbackPort => "Porta de loopback",
        Key::SyncFieldAllowedLogins => {
            "Logins do Tailscale permitidos (opcional, separados por vírgulas)"
        }
        Key::SyncFieldMagicDnsName => "Nome MagicDNS do host (device.tailnet.ts.net)",
        Key::SyncFieldSharedKey => "Chave compartilhada do host",
        Key::SyncActionConnect => "Conectar",
        Key::SyncActionSyncNow => "Sincronizar agora",
        Key::SyncActionDisconnect => "Desconectar",
        Key::SyncTailnetRoleLabel => "Função do Tailscale",
        Key::SyncTailnetRoleHost => "Hospedar aqui",
        Key::SyncTailnetRoleJoin => "Conectar-se a um host",
        Key::SyncTailnetKeyLabel => "Chave compartilhada",
        Key::SyncTailnetKeyCopy => "Copiar chave",
        Key::SyncTailnetKeyShow => "Mostrar chave",
        Key::SyncTailnetKeyHide => "Ocultar chave",
        Key::SyncTailnetKeyRotate => "Rotacionar chave",
        Key::SyncStatusNotConnected => {
            "Sem conexão. Escolha um provedor e um remoto explícito e depois clique em Conectar."
        }
        Key::SyncStatusTailnetHost => {
            "Este dispositivo hospeda. O Muninn serve o armazenamento de commits em 127.0.0.1 enquanto está aberto; o tailscale serve o publica na sua tailnet."
        }
        Key::SyncStatusTailnetJoin => {
            "Conecte-se a um host. Digite o nome MagicDNS completo do host e cole a chave de Copiar chave no host."
        }
        Key::SyncStatusConnectedSharedKey => {
            "Conectado. A chave compartilhada está no armazenamento de credenciais do sistema operacional. Clique em Sincronizar agora quando quiser."
        }
        Key::SyncStatusConnectedToken => {
            "Conectado. O token está no armazenamento de credenciais do sistema operacional. Clique em Sincronizar agora quando quiser."
        }
        Key::SyncStatusAskingGithubCode => "Solicitando ao GitHub um código de login…",
        Key::SyncStatusOpeningGoogle => "Abrindo o login do Google no seu navegador…",
        Key::AndroidSyncStatusOpeningGoogle => {
            "Pedindo acesso ao Drive aos serviços do Google Play…"
        }
        Key::SyncStatusWaitingGoogle => {
            "Conclua o login no Google no seu navegador. O Muninn aguarda a resposta em 127.0.0.1."
        }
        Key::SyncStatusSignedInAfterDisconnect => {
            "O login terminou depois de Desconectar; o token dele foi removido."
        }
        Key::SyncStatusTailnetJoined => {
            "Conectado. A chave compartilhada está no armazenamento de credenciais do sistema operacional. Sincronizar agora alcança o host pela sua tailnet."
        }
        Key::SyncStatusSyncStarted => "Sincronização iniciada. A janela continua respondendo.",
        Key::SyncStatusCancelling => {
            "Cancelando. Uma alteração que o provedor já aceitou é mantida e reconciliada."
        }
        Key::SyncStatusNoteChangedWhileSyncing => {
            "A nota aberta mudou durante a sincronização; o texto dela não foi sobrescrito."
        }
        Key::SyncStatusNothingConnected => "Nada está conectado. As notas locais não mudaram.",
        Key::SyncStatusDisconnected => {
            "Desconectado. As credenciais desta vinculação foram removidas. As notas locais e remotas não foram excluídas."
        }
        Key::SyncStatusSaveBeforeSync => {
            "Salve ou resolva a nota aberta antes de Sincronizar agora. O texto não salvo não é enviado nem sobrescrito."
        }
        Key::SyncStatusAlreadyRunning => "Já existe uma sincronização em andamento.",
        Key::SyncStatusFinishSignIn => {
            "Conclua o login primeiro ou clique em Desconectar para cancelar."
        }
        Key::SyncStatusConnectProvider => {
            "Conecte um provedor para este cofre antes de Sincronizar agora."
        }
        Key::SyncStatusWaitForRun => {
            "Aguarde a sincronização ou o login em andamento terminar, ou clique em Desconectar para cancelá-lo."
        }
        Key::SyncStatusWaitToRotateKey => {
            "Aguarde a sincronização em andamento terminar antes de rotacionar a chave."
        }
        Key::SyncStatusKeyRotated => {
            "Chave rotacionada; a chave antiga não funciona mais. Em cada dispositivo conectado, clique em Desconectar e entre novamente com a chave nova (Copiar chave)."
        }
        Key::SyncStatusCurrentConnectionKept => "A conexão atual não foi alterada.",
        Key::SyncWebHeading => "Sincronização neste navegador",
        Key::SyncWebHeadingCaption => {
            "Somente Sincronizar agora manual, um remoto por cofre do navegador. As configurações guardam o remoto; as credenciais ficam no armazenamento deste navegador."
        }
        Key::SyncWebProviderNote => {
            "O GitHub usa um token de acesso pessoal. O Google Drive entra pela janela do próprio Google; o Tailscale continua sendo uma porta só do aplicativo de desktop."
        }
        Key::SyncWebFieldPat => "Token de acesso pessoal",
        Key::SyncWebPatCaption => {
            "Mascarado e guardado apenas no armazenamento deste navegador: nunca em settings.json nem em um log. Um navegador não pode usar o chaveiro do sistema, então Desconectar o remove. Cole-o de novo para reconectar."
        }
        Key::SyncWebStatusNotConnected => {
            "Não conectado. Informe o repositório e um token de acesso pessoal, depois clique em Conectar."
        }
        Key::SyncWebStatusConnected => "Conectado. Sincronizar agora publica e baixa este cofre.",
        Key::SyncWebStatusDisconnected => {
            "Desconectado. O repositório e o token guardado foram removidos; as notas não."
        }
        Key::SyncWebErrorTokenMissing => {
            "Informe um token de acesso pessoal antes de Conectar, ou cole-o de novo se ele foi removido."
        }
        Key::SyncWebErrorTokenShape => {
            "Um token de acesso pessoal não tem espaços. Cole-o exatamente como o GitHub mostrou."
        }
        Key::SyncWebErrorBranch => "Informe o branch a sincronizar, por exemplo main.",
        Key::SyncWebErrorUnavailable => {
            "A sincronização precisa da versão de navegador; esta versão não tem worker de sincronização."
        }
        Key::SyncWebErrorWorker => {
            "O worker de sincronização parou de forma inesperada. Nada foi gravado durante a execução; rode Sincronizar agora de novo."
        }
        Key::SyncWebErrorBusy => "Já existe uma sincronização em andamento em outra aba.",
        Key::SyncWebErrorStateUnavailable => {
            "Este navegador não pode guardar o token: o armazenamento dele não está disponível."
        }
        Key::SyncWebDriveNote => {
            "O Drive mantém um histórico de commits gerenciado pelo aplicativo nos dados privados do Muninn, não em uma pasta visível. Conectar abre a janela de login do Google; nenhum token é exibido ou colado."
        }
        Key::SyncWebDriveUnconfigured => {
            "A sincronização com o Google Drive precisa de um id de cliente web nesta compilação. Registre um cliente OAuth de aplicativo web e compile de novo com MUNINN_GOOGLE_WEB_CLIENT_ID; veja docs/web.md."
        }
        Key::SyncWebDriveNotConnected => {
            "Não conectado. Informe o nome do armazenamento e clique em Conectar para entrar com o Google."
        }
        Key::SyncWebDriveConnected => {
            "Conectado ao Google Drive. Sincronizar agora publica e baixa este cofre."
        }
        Key::SyncWebDriveSigningIn => "Conclua o login no Google na janela…",
        Key::SyncWebDriveSignInFailed => {
            "O login no Google não foi concluído. Clique em Conectar para tentar de novo."
        }
        Key::SyncWebDriveTokenMissing => {
            "O login do Google está ausente neste navegador. Clique em Conectar para entrar de novo."
        }
        Key::SyncWebDriveStoreMissing => {
            "Informe o nome do armazenamento do Drive antes de Sincronizar agora."
        }
        Key::SyncWebDriveStoreShape => {
            "Um nome de armazenamento do Drive tem de 1 a 64 letras, dígitos, espaços, '.', '-' ou '_'."
        }
        Key::AndroidSyncErrorClientMismatch => {
            "O Google informa que este aplicativo não está registrado para o login do Google. Se o cliente OAuth for novo, aguarde alguns minutos e tente de novo. Verifique se o pacote com.muninn.android e o SHA-1 desta compilação estão registrados no cliente Android; uma compilação assinada pelo Play precisa de um cliente próprio para o SHA-1 de assinatura de aplicativos do Play."
        }
        Key::AndroidSyncErrorCancelled => {
            "O login do Google foi cancelado. Toque em Conectar para tentar de novo."
        }
        Key::AndroidSyncErrorDetails => "Detalhes",
        Key::AndroidSyncErrorConsentUnverified => {
            "O Google não concedeu acesso ao Drive para esta conta. Toque em Conectar e escolha uma conta que possa usar o Drive, ou peça à pessoa que administra o app para revisar a tela de consentimento OAuth."
        }
        Key::AndroidSyncErrorSignInInterrupted => {
            "O login do Google foi interrompido ou o código expirou. Toque em Conectar de novo para iniciar um novo login."
        }
        Key::AndroidSyncErrorAccessTokenExpired => {
            "O token do Google armazenado expirou; a próxima sincronização pede um novo aos serviços do Google Play, com consentimento se necessário."
        }
        Key::AndroidSyncErrorPlayServicesUnavailable => {
            "Os serviços do Google Play estão ausentes, desativados ou desatualizados. Atualize ou ative-os e toque em Conectar novamente."
        }
        Key::AndroidSyncErrorNoNetwork => {
            "O login do Google precisa de conexão de rede. Verifique sua conexão e toque em Conectar novamente."
        }
        Key::AndroidSyncErrorGrantExpired => {
            "A permissão anterior do Google para o Drive expirou. Toque em Conectar para entrar de novo."
        }
        Key::AndroidSyncDriveNote => {
            "O Drive mantém um histórico de commits gerenciado pelo app nos dados privados do Muninn, não em uma pasta visível. Conectar pede acesso ao Google Play services; nenhum token é exibido ou colado."
        }
        Key::AndroidSyncSafTitle => {
            "A sincronização com o Drive não está disponível para cofres de pastas"
        }
        Key::AndroidSyncSafBody => {
            "A sincronização funciona com cofres guardados dentro do Muninn. Volte para um cofre do aplicativo em Configurações, Cofres para usar a sincronização com o Drive. Uma pasta escolhida fica neste telefone e não é enviada."
        }
        Key::SyncErrorVaultNotCanonical => {
            "Esta pasta de cofre não pode ser canonicalizada, então não pode ser vinculada."
        }
        Key::SyncErrorGithubScope => {
            "Digite o proprietário e o repositório do GitHub antes de conectar."
        }
        Key::SyncErrorLoopbackPort => {
            "Digite uma porta de loopback entre 1024 e 65535 para o host."
        }
        Key::SyncErrorPasteSharedKey => {
            "Cole a chave compartilhada mostrada no host. Ela é guardada no armazenamento de credenciais do sistema operacional, não nas configurações."
        }
        Key::SyncErrorNotTailnetHost => "Este cofre não hospeda um armazenamento do Tailscale.",
        Key::SyncErrorSharedKeyMissing => {
            "A chave compartilhada está faltando no armazenamento de credenciais."
        }
        Key::SyncErrorTailnetKeyMissing => {
            "A chave compartilhada do Tailscale está faltando no armazenamento de credenciais. Desconecte e conecte novamente."
        }
        Key::SyncErrorCancelled => "Sincronização cancelada",
        Key::SyncErrorTimedOutAfterSend => {
            "Tempo esgotado após o envio de uma alteração; reconcilie antes de tentar novamente"
        }
        Key::SyncErrorTimedOutBeforeResponse => "Tempo esgotado antes de o provedor responder",
        Key::SyncErrorRateLimited => "Muitas solicitações",
        Key::SyncErrorLeaseBusy => "Outra instância do Muninn está gravando neste cofre",
        Key::SyncErrorSettingsNotObject => {
            "As configurações de sincronização não eram um objeto, então a sincronização está desativada."
        }
        Key::SyncErrorSettingsVersion => {
            "A versão das configurações de sincronização não é compatível, então a sincronização está desativada."
        }
        Key::SyncErrorSettingsVaultList => {
            "A lista de cofres de sincronização estava faltando, então a sincronização está desativada."
        }
        Key::SyncErrorSettingsBindingInvalid => {
            "Uma vinculação de sincronização era inválida e não foi carregada. A sincronização está desativada até que ela seja substituída."
        }
        Key::KanbanUiNotInsideVault => "o kanban não está dentro do cofre aberto",
        Key::KanbanUiThis => "o kanban",
        Key::KanbanUiFieldRefused => {
            "Não é possível sair: não foi possível salvar o kanban. Corrija o que impediu o salvamento ou desfaça as alterações e saia novamente."
        }
        Key::ErrorSaveKanbanBeforeRestore => {
            "Salve ou descarte o kanban atual antes de restaurar outro"
        }
        Key::PaletteTitle => "Paleta de comandos",
        Key::PaletteEmpty => "Nenhuma nota ou ação corresponde",
        Key::PaletteFooter => "↑↓ mover · Enter abrir · Esc fechar",
        Key::PaletteActionOpenLocalGraph => "Abrir o gráfico local",
        Key::PaletteActionSwitchVault => "Trocar de cofre",
        Key::PaletteActionOpenSettings => "Abrir as configurações",
        Key::PaletteActionNewNote => "Nova nota",
        Key::PaletteActionTogglePreview => "Alternar escrita / leitura",
        Key::PaletteActionToggleGraph => "Alternar gráfico",
        Key::PaletteActionToggleBoard => "Alternar quadro",
        Key::PaletteActionToggleKanban => "Alternar Kanban",
        Key::PaletteActionToggleFocusMode => "Alternar o modo de foco",
        Key::PaletteActionNewKanban => "Novo Kanban",
        Key::PaletteActionConvertToKanban => "Converter uma nota vazia em Kanban",
        Key::PaletteActionInsertDate => "Inserir data",
        Key::PaletteActionInsertTime => "Inserir hora",
        Key::PaletteActionImportDocument => "Importar documento…",
        Key::PaletteActionExportVault => "Exportar o cofre…",
        Key::PaletteActionImportVault => "Importar o cofre…",
        Key::PaletteHintGraphLocal => "Gráfico · Local",
        Key::PaletteHintVaults => "Cofres",
        Key::PaletteHintHelp => "Ajuda",
        Key::PaletteHintKanban => "Kanban",
        Key::PaletteKeywordsOpenLocalGraph => "gráfico local foco vizinhos alcance",
        Key::PaletteKeywordsSwitchVault => "cofre abrir recente pasta trocar",
        Key::PaletteKeywordsOpenSettings => "configurações preferências opções ajustes ajuda",
        Key::PaletteKeywordsNewNote => "nova nota criar adicionar",
        Key::PaletteKeywordsTogglePreview => "escrita leitura visualização editor modo",
        Key::PaletteKeywordsToggleGraph => "gráfico global local modo",
        Key::PaletteKeywordsToggleBoard => "quadro lousa excalidraw desenho tela esboço modo",
        Key::PaletteKeywordsToggleKanban => "kanban colunas cartões tarefas modo",
        Key::PaletteKeywordsToggleFocusMode => {
            "foco zen escrever sem distrações ocultar interface escurecer"
        }
        Key::PaletteKeywordsNewKanban => "kanban criar adicionar colunas cartões tarefas",
        Key::PaletteKeywordsConvertToKanban => {
            "kanban vazia em branco converter colunas cartões tarefas"
        }
        Key::PaletteKeywordsInsertDate => "hoje data",
        Key::PaletteKeywordsInsertTime => "hora relógio agora",
        Key::PaletteKeywordsImportDocument => {
            "importar documento docx doc word pdf office odt rtf epub csv"
        }
        Key::PaletteKeywordsExportVault => "exportar cofre backup cópia baixar zip arquivo salvar",
        Key::PaletteKeywordsImportVault => "importar cofre restaurar enviar zip arquivo abrir",
        Key::PaletteSectionRecent => "Recentes",
        Key::PaletteSectionNotes => "Notas",
        Key::PaletteSectionActions => "Ações",
        Key::PaletteSectionKanbans => "Kanbans",
        Key::BoardPageTitle => "Quadros",
        Key::BoardPageNew => "Novo quadro",
        Key::BoardPageEmptyTitle => "Ainda não há quadros",
        Key::BoardPageEmptyDetail => "Crie um com Novo quadro",
        Key::BoardPageEmptyHint => {
            "Um quadro é um arquivo Excalidraw no seu cofre. Crie um para começar a desenhar."
        }
        Key::BoardPageNoSelectionTitle => "Nenhum quadro selecionado",
        Key::BoardPageNoSelectionDetail => {
            "Escolha um quadro no seletor acima para ver o que ele contém"
        }
        Key::BoardPageTitleLabel => "Nome do quadro; clique duas vezes para renomear",
        Key::BoardPageUnreadableTitle => "Não foi possível ler este quadro",
        Key::BoardPageNoOpenTitle => "Nenhum quadro aberto",
        Key::BoardPageNoOpenDetail => {
            "Escolha um quadro no seletor acima ou crie um novo. Quadros são arquivos Excalidraw no seu cofre."
        }
        Key::BoardPageEmptyCanvas => "Ainda não há nada desenhado neste quadro",
        Key::BoardPageHint => pick(
            "Clique/arraste selecionar · Del excluir · ⌘Z desfazer · R D O A L P desenhar · H deslocar · ⌘L vincular nota · ⌘S salvar · 0 ajustar",
            "Clique/arraste selecionar · Del excluir · Ctrl+Z desfazer · R D O A L P desenhar · H deslocar · Ctrl+L vincular nota · Ctrl+S salvar · 0 ajustar",
        ),
        Key::BoardPageHintCompact => {
            "Escolha uma ferramenta para desenhar · arraste para selecionar ou mover · mão desloca a vista · toque duas vezes para ajustar"
        }
        Key::BoardZoomIn => "Aproximar",
        Key::BoardZoomOut => "Afastar",
        Key::BoardUndo => "Desfazer",
        Key::BoardRedo => "Refazer",
        Key::BoardEditText => "Editar texto",
        Key::BoardDone => "Concluído",
        Key::BoardPagePickerLabel => "Escolher um quadro",
        Key::BoardPagePickerHelp => "Abrir a lista de quadros",
        Key::BoardPagePickerMenu => "Quadros",
        Key::BoardToolToolbar => "Ferramentas do quadro",
        Key::BoardToolHand => "Mão",
        Key::BoardToolHandHelp => "Deslocar o quadro (H)",
        Key::BoardToolSelect => "Selecionar",
        Key::BoardToolSelectHelp => "Selecionar e mover elementos (V)",
        Key::BoardToolRectangle => "Retângulo",
        Key::BoardToolRectangleHelp => "Desenhar um retângulo (R)",
        Key::BoardToolDiamond => "Losango",
        Key::BoardToolDiamondHelp => "Desenhar um losango (D)",
        Key::BoardToolEllipse => "Elipse",
        Key::BoardToolEllipseHelp => "Desenhar uma elipse (O)",
        Key::BoardToolArrow => "Seta",
        Key::BoardToolArrowHelp => "Desenhar uma seta (A)",
        Key::BoardToolLine => "Linha",
        Key::BoardToolLineHelp => "Desenhar uma linha (L)",
        Key::BoardToolFreedraw => "Traço livre",
        Key::BoardToolFreedrawHelp => "Desenhar à mão livre (P ou X)",
        Key::BoardToolText => "Texto",
        Key::BoardToolTextHelp => "Posicionar texto e depois digitar (T)",
        Key::BoardLinkTitle => "Vincular nota",
        Key::BoardLinkHelp => pick(
            "Vincular os elementos selecionados a uma nota (⌘L)",
            "Vincular os elementos selecionados a uma nota (Ctrl+L)",
        ),
        Key::BoardLinkName => "Nome ou caminho da nota",
        Key::BoardLinkHint => "um nome ou caminho do cofre · vazio desfaz o vínculo",
        Key::BoardRenameName => "Nome do quadro",
        Key::BoardPaletteTitle => "Cores do quadro",
        Key::BoardPaletteHelp => "Cores de traço e preenchimento",
        Key::BoardPaletteOpen => "Paleta de cores",
        Key::BoardPaletteClose => "Fechar a paleta de cores",
        Key::BoardPaletteStroke => "Traço",
        Key::BoardPaletteFill => "Preenchimento",
        Key::BoardPaletteSwatchBlack => "preto",
        Key::BoardPaletteSwatchGrey => "cinza",
        Key::BoardPaletteSwatchRed => "vermelho",
        Key::BoardPaletteSwatchOrange => "laranja",
        Key::BoardPaletteSwatchYellow => "amarelo",
        Key::BoardPaletteSwatchGreen => "verde",
        Key::BoardPaletteSwatchBlue => "azul",
        Key::BoardPaletteSwatchPurple => "roxo",
        Key::BoardPaletteSwatchTransparent => "transparente",
        Key::GraphPageEmpty => "Não há notas para desenhar",
        Key::GraphPageFindNode => "Buscar um nó do gráfico",
        Key::GraphPageFindPlaceholder => "Buscar nó · Enter",
        Key::GraphPageSelected => "SELECIONADO",
        Key::GraphPageHint => {
            "Setas focar · Enter abrir · +/- aproximar/afastar · 0/F ajustar · I isolar · Arrastar deslocar · Rolar aproximar/afastar"
        }
        Key::GraphScopeGlobal => "Global",
        Key::GraphScopeLocal => "Local",
        Key::GraphActionFit => "Ajustar",
        Key::GraphActionReset => "Redefinir",
        Key::GraphActionIsolate => "Isolar",
        Key::GraphActionOpenNote => "Abrir nota",
        Key::KanbanSectionDatesTitle => "Datas e horas",
        Key::KanbanSectionDatesCaption => {
            "Como as datas e as horas são digitadas, escritas e exibidas."
        }
        Key::KanbanSectionTagsTitle => "Etiquetas",
        Key::KanbanSectionTagsCaption => {
            "Etiquetas dos cartões e a lista de cores de etiqueta preservada."
        }
        Key::KanbanSectionMetadataTitle => "Metadados da nota vinculada",
        Key::KanbanSectionMetadataCaption => {
            "Chaves exibidas no rodapé do cartão a partir da primeira nota vinculada."
        }
        Key::KanbanSectionArchiveTitle => "Arquivados",
        Key::KanbanSectionArchiveCaption => {
            "O que o arquivamento escreve e quantos cartões ficam arquivados."
        }
        Key::KanbanSectionBoardTitle => "Quadro e cartões",
        Key::KanbanSectionBoardCaption => {
            "Largura da coluna, edição de cartões e botões do cabeçalho."
        }
        Key::KanbanSectionAppTitle => "Aplicativo",
        Key::KanbanSectionAppCaption => {
            "Opções para todos os quadros; não há substituição por quadro."
        }
        Key::KanbanChoiceEnter => "Enter",
        Key::KanbanChoiceShiftEnter => "Shift+Enter",
        Key::KanbanChoiceStart => "Início",
        Key::KanbanChoiceEnd => "Fim",
        Key::KanbanChoicePrepend => "Inserir no início",
        Key::KanbanChoiceAppend => "Adicionar ao final",
        Key::KanbanUiDefaultsNote => {
            "O rodapé de configurações do próprio quadro tem prioridade; caso contrário, estes valores valem para todos os quadros."
        }
        Key::KanbanUiBoardSettings => "Configurações do quadro",
        Key::KanbanUiChangesWriteOnly => {
            "As alterações gravam apenas essa chave no rodapé de configurações desta nota e podem ser desfeitas."
        }
        Key::KanbanUiNoMetadataKeys => "Nenhuma chave de metadados",
        Key::KanbanUiNoTagColours => "Nenhuma cor de etiqueta",
        Key::KanbanUiKeptAsWritten => "Mantido como escrito. Visualizar nunca o reescreve.",
        Key::KanbanUiSourceBoardIgnored => "Valor do quadro ignorado",
        Key::KanbanUiSourceBoardOverride => "Substituição do quadro",
        Key::KanbanUiSourceAppIgnored => "Valor do aplicativo ignorado",
        Key::KanbanUiSourceAppDefault => "Padrão do aplicativo",
        Key::KanbanUiSourceDefault => "Padrão",
        Key::KanbanUiResetBuiltIn => "Redefinir para o padrão interno",
        Key::KanbanUiResetBoard => "Redefinir quadro",
        Key::KanbanUiResetAppDefault => "Redefinir padrão do aplicativo",
        Key::KanbanUiRemove => "Remover",
        Key::KanbanUiAdd => "Adicionar",
        Key::KanbanUiContainsMarkdown => "Contém Markdown",
        Key::KanbanUiNewMetadataKey => "Nova chave de metadados",
        Key::KanbanUiUnlimited => "Ilimitado",
        Key::KanbanPageTitle => "Kanban",
        Key::KanbanPageViewSwitcher => "Visão do Kanban",
        Key::KanbanPageFilter => "Filtrar",
        Key::KanbanPageClearFilters => "Limpar filtros",
        Key::KanbanPageOpenMarkdown => "Abrir como Markdown",
        Key::KanbanPageResolveConflict => "Resolver conflito",
        Key::KanbanPageEmptyTitle => "Nenhum kanban aberto",
        Key::KanbanPageEmptyDetail => pick(
            "Selecione uma nota de kanban e pressione ⌘5 para vê-la como quadro.",
            "Selecione uma nota de kanban e pressione Ctrl+5 para vê-la como quadro.",
        ),
        Key::KanbanPageInvalidTitle => "Esta nota não pode ser exibida como kanban",
        Key::KanbanPageInvalidDetail => {
            "O rodapé de configurações dela está incompleto ou não é JSON válido. O arquivo é deixado como está."
        }
        Key::KanbanLaneComplete => "Concluída",
        Key::KanbanLaneNew => "Nova coluna",
        Key::KanbanLaneAdd => "Adicionar coluna",
        Key::KanbanLaneTitle => "Título da coluna",
        Key::KanbanLaneCardLimit => "Limite de cartões",
        Key::KanbanLaneNoLimit => "Sem limite",
        Key::KanbanCardText => "Texto do cartão",
        Key::KanbanCardOpenLink => "Abrir link",
        Key::KanbanViewBoard => "Quadro",
        Key::KanbanViewList => "Lista",
        Key::KanbanViewTable => "Tabela",
        Key::KanbanViewBoardTab => "Visão de quadro",
        Key::KanbanViewListTab => "Visão de lista",
        Key::KanbanViewTableTab => "Visão de tabela",
        Key::KanbanViewNoLanes => "Não há colunas neste quadro",
        Key::KanbanViewNoCards => "Não há cartões",
        Key::KanbanViewNoMatchingCards => "Nenhum cartão correspondente",
        Key::KanbanViewCardsByLane => "Cartões por coluna",
        Key::KanbanViewColumns => "Coluna, Cartão, Data, Etiquetas, Progresso",
        Key::KanbanViewColumnLane => "Coluna",
        Key::KanbanViewColumnCard => "Cartão",
        Key::KanbanViewColumnDate => "Data",
        Key::KanbanViewColumnTags => "Etiquetas",
        Key::KanbanViewColumnProgress => "Progresso",
        Key::KanbanFilterFind => "Buscar no quadro",
        Key::KanbanFilterTitle => "Filtrar cartões",
        Key::KanbanFilterText => "Texto",
        Key::KanbanFilterDate => "Data",
        Key::KanbanFilterAnyDate => "Qualquer data",
        Key::KanbanFilterOverdue => "Atrasado",
        Key::KanbanFilterStatus => "Status",
        Key::KanbanFilterAny => "Qualquer",
        Key::KanbanFilterOpen => "Aberto",
        Key::KanbanFilterDone => "Concluído",
        Key::KanbanFilterClearAll => "Limpar tudo",
        Key::KanbanFilterDateError => {
            "Um filtro de data usa YYYY-MM-DD; o intervalo não é aplicado."
        }
        Key::KanbanFilterPreviousMatch => "Correspondência anterior",
        Key::KanbanFilterNextMatch => "Próxima correspondência",
        Key::KanbanFilterCloseFind => "Fechar a busca",
        Key::KanbanArchiveEmpty => "Nenhum cartão arquivado.",
        Key::KanbanArchiveDelete => "Excluir",
        Key::KanbanArchiveRestore => "Restaurar",
        Key::KanbanArchiveRestoreTo => "Restaurar em…",
        Key::KanbanPickerAddDate => "Adicionar data",
        Key::KanbanPickerAddTime => "Adicionar hora",
        Key::KanbanPickerAddADate => "Adicionar uma data",
        Key::KanbanPickerAddATime => "Adicionar uma hora",
        Key::KanbanPickerHour => "Hora",
        Key::KanbanPickerMinute => "Minuto",
        Key::KanbanPickerNow => "Agora",
        Key::KanbanPickerPreviousMonth => "Mês anterior",
        Key::KanbanPickerNextMonth => "Próximo mês",
        Key::KanbanPickerDays => "Dias",
        Key::KanbanSettingDateTriggerLabel => "Gatilho de data",
        Key::KanbanSettingDateTriggerHelp => "Digitado antes de uma data, como em @{2026-11-12}.",
        Key::KanbanSettingTimeTriggerLabel => "Gatilho de hora",
        Key::KanbanSettingTimeTriggerHelp => "Digitado antes de uma hora, como em @@{14:30}.",
        Key::KanbanSettingDateFormatLabel => "Formato de data",
        Key::KanbanSettingDateFormatHelp => {
            "Escrito dentro de um token de data novo; YYYY, MM, DD, MMMM e Do são tokens."
        }
        Key::KanbanSettingTimeFormatLabel => "Formato de hora",
        Key::KanbanSettingTimeFormatHelp => {
            "Escrito dentro de um token de hora novo; HH, mm, h e A são tokens."
        }
        Key::KanbanSettingDateDisplayFormatLabel => "Formato de exibição de data",
        Key::KanbanSettingDateDisplayFormatHelp => "Como uma data é exibida no rodapé do cartão.",
        Key::KanbanSettingShowRelativeDateLabel => "Mostrar data relativa",
        Key::KanbanSettingShowRelativeDateHelp => "Adiciona hoje ou em N dias ao lado da data.",
        Key::KanbanSettingHideDateInTitleLabel => "Ocultar a data no título",
        Key::KanbanSettingHideDateInTitleHelp => {
            "Mantém os tokens de data e hora fora do texto principal do cartão."
        }
        Key::KanbanSettingLinkDateToDailyNoteLabel => "Vincular a data à nota diária",
        Key::KanbanSettingLinkDateToDailyNoteHelp => {
            "Faz a data exibida virar um link para a nota diária dela."
        }
        Key::KanbanSettingHideTagsInTitleLabel => "Ocultar as etiquetas no título",
        Key::KanbanSettingHideTagsInTitleHelp => {
            "Mantém as etiquetas (#) fora do texto principal do cartão."
        }
        Key::KanbanSettingShowTagsAtBottomLabel => "Mostrar as etiquetas no rodapé",
        Key::KanbanSettingShowTagsAtBottomHelp => "Desenha chips de etiqueta no rodapé do cartão.",
        Key::KanbanSettingTagColorsLabel => "Cores de etiqueta",
        Key::KanbanSettingTagColorsHelp => {
            "Mantido como escrito. O Muninn ainda não tem editor de cores."
        }
        Key::KanbanSettingLinkedPageMetadataLabel => "Metadados da nota vinculada",
        Key::KanbanSettingLinkedPageMetadataHelp => {
            "Chaves exibidas no rodapé do cartão a partir da primeira nota vinculada."
        }
        Key::KanbanSettingShowMissingMetadataLabel => "Mostrar metadados ausentes",
        Key::KanbanSettingShowMissingMetadataHelp => {
            "Desenha chave: — quando a nota vinculada ou a chave está ausente."
        }
        Key::KanbanSettingArchiveWithDateLabel => "Arquivar com data",
        Key::KanbanSettingArchiveWithDateHelp => {
            "Adiciona a data ao texto do cartão quando ele é arquivado."
        }
        Key::KanbanSettingArchiveDateFormatLabel => "Formato de data do arquivamento",
        Key::KanbanSettingArchiveDateFormatHelp => {
            "O formato de data usado ao arquivar; os mesmos tokens de Formato de data."
        }
        Key::KanbanSettingArchiveDatePositionLabel => "Posição da data do arquivamento",
        Key::KanbanSettingArchiveDatePositionHelp => "Início ou fim do texto do cartão arquivado.",
        Key::KanbanSettingArchiveDateSeparatorLabel => "Separador da data do arquivamento",
        Key::KanbanSettingArchiveDateSeparatorHelp => {
            "Texto entre o cartão e a data dele; um valor vazio os une."
        }
        Key::KanbanSettingMaxArchiveCardsLabel => "Máximo de cartões arquivados",
        Key::KanbanSettingMaxArchiveCardsHelp => {
            "Os cartões arquivados mais antigos acima desse número são descartados. 0 significa ilimitado."
        }
        Key::KanbanSettingLaneWidthLabel => "Largura da coluna",
        Key::KanbanSettingLaneWidthHelp => {
            "Largura da coluna em pontos; o quadro limita o que desenha a 120–720."
        }
        Key::KanbanSettingNewLineTriggerLabel => "Gatilho de nova linha",
        Key::KanbanSettingNewLineTriggerHelp => {
            "No editor de cartões, Enter confirma e Shift+Enter quebra a linha, ou o contrário."
        }
        Key::KanbanSettingNewCardInsertionLabel => "Posição dos cartões novos",
        Key::KanbanSettingNewCardInsertionHelp => {
            "Onde o botão + Adicionar cartão coloca o cartão novo."
        }
        Key::KanbanSettingShowCheckboxesLabel => "Mostrar caixas de seleção",
        Key::KanbanSettingShowCheckboxesHelp => "Desenha a caixa de concluído de cada cartão.",
        Key::KanbanSettingShowFilterButtonLabel => "Botão de filtro",
        Key::KanbanSettingShowFilterButtonHelp => "Mostra o botão Filtrar do cabeçalho.",
        Key::KanbanSettingShowArchiveButtonLabel => "Botão de arquivamento",
        Key::KanbanSettingShowArchiveButtonHelp => "Mostra o botão Arquivar do cabeçalho.",
        Key::KanbanSettingShowOpenMarkdownButtonLabel => "Botão Abrir como Markdown",
        Key::KanbanSettingShowOpenMarkdownButtonHelp => {
            "Mostra o botão Abrir como Markdown do cabeçalho."
        }
        Key::KanbanSettingNewNoteFolderLabel => "Pasta de notas novas",
        Key::KanbanSettingNewNoteFolderHelp => {
            "Pasta para Nova nota a partir do cartão; vazia usa a pasta de Nova nota."
        }
        Key::KanbanSettingNewNoteTemplateLabel => "Modelo de nota nova",
        Key::KanbanSettingNewNoteTemplateHelp => {
            "Um caminho de nota cujo texto inicia a nota nova; vazio usa o modelo de nota do aplicativo."
        }
        Key::KanbanSettingKanbanAutosaveLabel => "Salvamento automático das edições do kanban",
        Key::KanbanSettingKanbanAutosaveHelp => pick(
            "Salva as edições do kanban pendentes quando você para de editar. Desativado deixa o salvamento para ⌘S.",
            "Salva as edições do kanban pendentes quando você para de editar. Desativado deixa o salvamento para Ctrl+S.",
        ),
        Key::StatusSaving => "Salvando…",
        Key::StatusSaved => "Salvo",
        Key::StatusAutosaveOn => "Salvamento automático ativo",
        Key::StatusRetry => "Tentar novamente",
        Key::StatusUndo => "Desfazer",
        Key::RecoveryRestore => "Restaurar",
        Key::RecoveryRestoreAll => "Restaurar tudo",
        Key::RecoveryDismiss => "Descartar",
        Key::RecoveryWriteEdits => "— Edições de escrita",
        Key::RecoveryKanbanEdits => "— Edições do Kanban",
        Key::UpdateAvailableTitle => "Atualização disponível",
        Key::UpdateNow => "Atualizar",
        Key::UpdateDownloading => "Baixando…",
        Key::UpdateVerifying => "Verificando…",
        Key::UpdateExtracting => "Extraindo…",
        Key::UpdateInstalling => "Instalando…",
        Key::UpdateInterrupted => "a atualização parou inesperadamente",
        Key::UpdateReleaseNotes => "Notas da versão",
        Key::UpdateDismiss => "Descartar",
        Key::UpdateHintAppImage => "Baixe o novo AppImage na página da versão.",
        Key::UpdateHintAur => "Atualize com o seu assistente de AUR.",
        Key::UpdateHintDeb => "Baixe e instale o novo .deb.",
        Key::UpdateHintTarball => "Execute install.sh novamente ou baixe o novo arquivo tar.",
        Key::UpdateHintUnknown => "Veja a página da versão.",
        Key::UpdateOpenFailed => "Não foi possível abrir a página da versão no navegador.",
        Key::BrokenAllResolve => "Todos os links foram resolvidos",
        Key::BrokenTitle => "Links não resolvidos",
        Key::TopbarNoNoteSelected => "Nenhuma nota selecionada",
        Key::TopbarOpenAsKanban => "Abrir como kanban",
        Key::TrashTitle => "Lixeira",
        Key::TrashEmptyAction => "Esvaziar a lixeira",
        Key::TrashExplainer => {
            "As notas excluídas ficam aqui até serem desfeitas ou removidas permanentemente. No máximo 500 arquivos ou 100 MB são mantidos; a pasta com o carimbo de data mais antigo é podada primeiro."
        }
        Key::TrayShow => "Mostrar Muninn",
        Key::TrayNewNote => "Nova nota",
        Key::TraySyncNow => "Sincronizar agora",
        Key::TrayQuit => "Sair do Muninn",
        Key::TrayNotConnected => "Sem conexão.",
        Key::TrayTooltip => "Muninn",
        Key::ErrorEnterVaultPath => "Digite um caminho de pasta do cofre",
        Key::ErrorEnterNewVaultPath => "Digite um caminho de pasta para o cofre novo",
        Key::ErrorVaultFolderUnsupported => {
            "Esta versão mantém o cofre no armazenamento do aplicativo; não há pasta para abrir."
        }
        Key::ErrorVaultMissing => "Esse cofre não está mais neste telefone",
        Key::ErrorVaultNameEmpty => "Digite um nome para o novo cofre",
        Key::ErrorVaultNameInvalid => {
            "Use um nome sem barras ou pontos iniciais, com até 64 caracteres"
        }
        Key::ErrorVaultNameTaken => "Já existe um cofre com esse nome",
        Key::ErrorSaveNoteBeforeSwitch => "Salve ou resolva a nota atual antes de trocar de cofre",
        Key::ErrorSaveBoardBeforeSwitch => "Salve o quadro atual antes de trocar de cofre",
        Key::ErrorSaveKanbanBeforeSwitch => "Salve o kanban atual antes de trocar de cofre",
        Key::ErrorSaveNoteBeforeRestore => {
            "Salve ou descarte a nota atual antes de restaurar outra"
        }
        Key::ErrorSaveBoardBeforeRestore => {
            "Salve ou descarte o quadro atual antes de restaurar outro"
        }
        Key::ErrorSaveBoardBeforeRescan => {
            "Salve o quadro atual antes de verificar o cofre novamente"
        }
        Key::ErrorOpenerHintUnix => {
            "Instale xdg-utils (para xdg-open) ou abra o arquivo manualmente."
        }
        Key::ErrorNoFileOpener => {
            "Não há nenhum aplicativo documentado para abrir arquivos nesta plataforma; abra o arquivo manualmente"
        }
        Key::ErrorOpenerHintMacos => {
            "O comando `open` do sistema falhou; abra o arquivo pelo Finder."
        }
        Key::ErrorOpenerHintWindows => {
            "O aplicativo do sistema não conseguiu abrir o arquivo; abra-o pelo Explorador de Arquivos."
        }
        Key::ErrorOpenerHintOther => "Abra o arquivo manualmente.",
        Key::ErrorDocumentBoard => "quadro",
        Key::ErrorDocumentKanban => "kanban",
        Key::ImportDocument => "Importar documento…",
        Key::ImportDocumentHelp => "Importar um documento como nota nova",
        Key::ImportDialogTitle => "Importar documento",
        Key::ImportDialogFilterDocuments => "Documentos",
        Key::ErrorImportDialogUnavailable => {
            "Não há diálogo de arquivos neste ambiente; arraste o documento para a janela."
        }
        Key::StatusTrashEmptied => "Lixeira esvaziada",
        Key::StatusLinkCopied => "Link do cartão copiado",
        Key::ConflictExternalChange => "Alteração externa detectada",
        Key::ConflictFileDeleted => "arquivo excluído externamente",
        Key::ConflictChangedOnDisk => "Alterado no disco por outro aplicativo",
        Key::ConflictMissingOnDisk => "Removido ou renomeado no disco",
        Key::ConflictKeepMine => "Manter a minha",
        Key::ConflictLoadTheirs => "Carregar a versão externa",
        Key::ConflictSaveCopy => "Salvar cópia",
        Key::ConflictDiscard => "Descartar",
        Key::CommonAppName => "Muninn",
        Key::CommonDelete => "Excluir",
        Key::CommonEdit => "Editar",
        Key::CommonMove => "Mover",
        Key::CommonNewNote => "Nova nota",
        Key::CommonOpen => "Abrir",
        Key::CommonRename => "Renomear",
        Key::CommonResults => "Resultados",
        Key::CommonVaultRoot => "Raiz do cofre",
        Key::CommonDismiss => "Descartar",
        Key::CommonOn => "Ativado",
        Key::CommonOff => "Desativado",
        Key::SidebarNoNotesTitle => "Ainda não há notas",
        Key::SidebarNoNotesHint => "Adicione arquivos .md aqui ou crie um abaixo.",
        Key::SidebarNoMatchTitle => "Nenhuma nota corresponde",
        Key::SidebarNoMatchHint => "Tente outra busca.",
        Key::SidebarSearch => "Buscar notas",
        Key::SidebarLinksOk => "links ok",
        Key::SidebarKanbans => "KANBANS",
        Key::SidebarBoards => "QUADROS",
        Key::SidebarTheVaultRoot => "a raiz do cofre",
        Key::SettingsTitle => "Configurações",
        Key::TopbarSettingsHelp => pick("Configurações (⌘,)", "Configurações (Ctrl+,)"),
        Key::TopbarHideSidebar => "Ocultar a barra lateral",
        Key::TopbarShowSidebar => "Mostrar a barra lateral",
        Key::SettingsChangesSave => "As alterações são salvas automaticamente.",
        Key::SettingsClose => "Fechar as configurações (Esc)",
        Key::VaultIndexTitle => "Índice do cofre",
        Key::VaultIndexOpen => "Abrir índice do cofre",
        Key::VaultIndexHint => "Arquivos",
        Key::VaultIndexKeywords => "índice cofre arquivos pastas anexos navegar caminho",
        Key::VaultIndexSubtitle => "Todos os arquivos do cofre, com o caminho da pasta.",
        Key::VaultIndexEmpty => "Ainda não há arquivos neste cofre.",
        Key::VaultIndexRefresh => "Atualizar",
        Key::VaultIndexOpenFile => "Abrir arquivo",
        Key::VaultIndexCannotOpen => "Não é possível abrir este arquivo neste dispositivo",
        Key::VaultIndexLimited => "Mostrando os primeiros 1000 de",
        Key::SettingsSection => "Seção de configurações",
        Key::SettingsAutosave => "Salvamento automático",
        Key::SettingsDiagnostics => "Diagnóstico",
        Key::SettingsCopyDiagnostics => "Copiar o diagnóstico",
        Key::SettingsReportIssue => "Relatar um problema no GitHub",
        Key::SettingsThemeOmarchy => "Omarchy",
        Key::SettingsThemeSystem => "Sistema",
        Key::SettingsThemeDark => "Escuro",
        Key::SettingsThemeLight => "Claro",
        Key::SettingsMotionSystem => "Sistema",
        Key::SettingsMotionOn => "Ativado",
        Key::SettingsMotionOff => "Desativado",
        Key::SettingsEffectsClassic => "Clássico",
        Key::SettingsEffectsElectric => "Elétrico",
        Key::SettingsEffectsOff => "Desativado / Mínimo",
        Key::SettingsIntensitySubtle => "Sutil",
        Key::SettingsIntensityBalanced => "Equilibrado",
        Key::SettingsIntensityIntense => "Intenso",
        Key::WelcomeGraphLabel => "Abrir o gráfico de links",
        Key::WelcomeGraphHelp => "Veja como as notas se conectam por meio de [[links]]",
        Key::WelcomeGraphPill => "[[uma nota]] → gráfico",
        Key::PreviewEmptyNote => "Esta nota está vazia. Escreva algo no editor.",
        Key::PreviewStartWriting => "Crie uma nota para começar a escrever.",
        Key::PreviewEditor => "Editor de notas",
        Key::PreviewEditorPlaceholder => "Comece a escrever. Digite [[ para vincular outra nota.",
        Key::PreviewCompletions => "Autocompletar",
        Key::PreviewAttachments => "ANEXOS",
        Key::PreviewAttachmentsNote => "Os arquivos ficam fora do índice de notas",
        Key::PreviewPropertiesTitle => "PROPRIEDADES",
        Key::PreviewPropertiesRawTitle => "YAML BRUTO",
        Key::PreviewPropertiesToggle => "Mostrar ou ocultar propriedades",
        Key::SettingsPropertiesVisibilityTitle => "Propriedades da nota no modo Leitura",
        Key::SettingsPropertiesVisibilityCaption => {
            "Mostra o cabeçalho YAML acima do corpo. Edite propriedades planas explicitamente; YAML desconhecido é preservado."
        }
        Key::SettingsPropertiesVisible => "Propriedades",
        Key::SettingsPropertiesHidden => "Oculto",
        Key::SettingsPropertiesRaw => "YAML bruto",
        Key::PreviewOpen => "Abrir",
        Key::PreviewOpenBoard => "Abrir quadro",
        Key::PreviewMissingFile => "arquivo ausente",
        Key::PreviewBoardKind => "quadro",
        Key::PreviewAttachmentKind => "anexo",
        Key::PreviewMissing => "ausente",
        Key::PreviewNoOutgoing => "Nenhum link de saída",
        Key::PreviewNoBacklinks => "Ainda não há backlinks",
        Key::PreviewLinks => "LINKS",
        Key::PreviewOutgoing => "LINKS DE SAÍDA",
        Key::PreviewBacklinks => "BACKLINKS",
        Key::PreviewGraph => "GRÁFICO",
        Key::PreviewGraphHint => "Veja esta nota e tudo o que ela toca.",
        Key::PreviewFind => "Buscar na nota",
        Key::StartupScanning => "Verificando seu cofre",
        Key::StartupScanCancelled => "Verificação cancelada",
        Key::StartupCouldNotOpen => "Não foi possível abrir o cofre",
        Key::StartupRetryHint => pick(
            "Tentar novamente verifica o cofre outra vez, ou escolha outra pasta em Configurações (⌘,).",
            "Tentar novamente verifica o cofre outra vez, ou escolha outra pasta em Configurações (Ctrl+,).",
        ),
        Key::StartupPickFolderHint => pick(
            "Escolha outra pasta em Configurações (⌘,), ou passe --vault / defina MUNINN_VAULT.",
            "Escolha outra pasta em Configurações (Ctrl+,), ou passe --vault / defina MUNINN_VAULT.",
        ),
        Key::ModeWrite => "Escrita",
        Key::ModeRead => "Leitura",
        Key::ModeGraph => "Gráfico",
        Key::ModeBoard => "Quadro",
        Key::ModeKanban => "Kanban",
        Key::FocusExit => "Sair do modo de foco",
        Key::FocusEnter => "Modo de foco",
        Key::MenuOpenExternally => "Abrir externamente",
        Key::MenuReveal => "Mostrar no gerenciador de arquivos",
        Key::MenuMoveTo => "Mover para…",
        Key::MenuNewNoteHere => "Nova nota aqui",
        Key::MenuNewFolder => "Nova pasta…",
        Key::MenuInsertBefore => "Inserir cartão antes",
        Key::MenuInsertAfter => "Inserir cartão depois",
        Key::MenuDuplicate => "Duplicar",
        Key::MenuMarkOpen => "Marcar como aberto",
        Key::MenuMarkDone => "Marcar como concluído",
        Key::MenuChangeDate => "Alterar data…",
        Key::MenuAddDate => "Adicionar uma data…",
        Key::MenuChangeTime => "Alterar hora…",
        Key::MenuAddTime => "Adicionar uma hora…",
        Key::MenuSplitCard => "Dividir cartão",
        Key::MenuCopyLink => "Copiar link do cartão",
        Key::MenuNewNoteFromCard => "Nova nota a partir do cartão",
        Key::MenuMarkAllDone => "Marcar todos os cartões como concluídos",
        Key::MenuNoteActions => "Ações da nota",
        Key::MenuFolderActions => "Ações da pasta",
        Key::MenuBoardActions => "Ações do quadro",
        Key::MenuCardActions => "Ações do cartão",
        Key::MenuLaneActions => "Ações da coluna",
        Key::MenuArchiveActions => "Ações dos arquivados",
        Key::MenuMoveToLane => "Mover para a coluna",
        Key::LinkImpactHere => "aqui",
        Key::LinkImpactIntoFolder => "a esta pasta",
        Key::LinkThisNote => "Esta nota",
        Key::LinkNameFallback => "Link",
        Key::RenameRewriteLinks => "Reescrever os links para o novo nome",
        Key::RenameLeaveDangling => "Deixar os links sem resolução",
        Key::DeleteNoteQuestion => "Excluir esta nota?",
        Key::DeleteFolderQuestion => "Excluir a pasta? (somente se vazia)",
        Key::NewNoteName => "Nome da nota nova",
        Key::NoteNamePlaceholder => "Nome da nota",
        Key::RenameNoteName => "Renomear nota",
        Key::FolderNamePlaceholder => "Nome da pasta",
        Key::NewFolderName => "Nome da pasta nova",
        Key::RenameFolderName => "Renomear pasta",
        Key::PaletteMissingNote => "Nota ausente",
        Key::PaletteKanbanRoot => "Kanban · Raiz do cofre",
        Key::BoardRenameSaveFirst => "Salve o quadro primeiro: não foi possível salvar",
        Key::KanbanFilterToday => "hoje",
        Key::KanbanFilterOverdueWord => "atrasado",
        Key::KanbanFilterOpenWord => "aberto",
        Key::KanbanFilterDoneWord => "concluído",
        Key::KanbanDailyNoteLink => "Abrir a nota diária da data",
        Key::KanbanLaneMoveUp => "Mover para cima",
        Key::KanbanLaneMoveTop => "Mover para o topo",
        Key::KanbanLaneMoveDown => "Mover para baixo",
        Key::KanbanLaneMoveBottom => "Mover para o final",
        Key::KanbanLaneMovePreviousList => "Mover para a coluna anterior",
        Key::KanbanLaneMoveNextList => "Mover para a próxima coluna",
        Key::KanbanLaneMoveToList => "Mover para uma coluna…",
        Key::KanbanLaneInsertBefore => "Inserir coluna antes",
        Key::KanbanLaneInsertAfter => "Inserir coluna depois",
        Key::KanbanLaneMoveLeft => "Mover a coluna para a esquerda",
        Key::KanbanLaneMoveRight => "Mover a coluna para a direita",
        Key::KanbanLaneRename => "Renomear coluna",
        Key::KanbanLaneLimit => "Limite de cartões…",
        Key::KanbanLaneMarkNotDone => "Marcar como coluna não concluída",
        Key::KanbanLaneMarkDone => "Marcar como coluna concluída",
        Key::KanbanLaneSortText => "Classificar por texto",
        Key::KanbanLaneSortDate => "Classificar por data",
        Key::KanbanLaneSortTags => "Classificar por etiquetas",
        Key::KanbanLaneDelete => "Excluir coluna",
        Key::KanbanLaneDeleteCards => "Excluir a coluna e os cartões dela",
        Key::KanbanLaneDeleteText => "Excluir a coluna e o texto de nota dela",
        Key::KanbanCardFallback => "Cartão",
        Key::KanbanCardMarkDone => "Marcar como concluído",
        Key::KanbanCardMarkOpen => "Marcar como não concluído",
        Key::KanbanCardChecklistItem => "Item da lista de tarefas",
        Key::KanbanEditAddCard => "adicionar o cartão",
        Key::KanbanEditEditCard => "editar o cartão",
        Key::KanbanEditDeleteCard => "excluir o cartão",
        Key::KanbanEditDuplicateCard => "duplicar o cartão",
        Key::KanbanEditSplitCard => "dividir o cartão",
        Key::KanbanEditChangeDoneMark => "alterar a marcação de concluído",
        Key::KanbanEditToggleChecklistItem => "alternar o item da lista de tarefas",
        Key::KanbanEditMarkCardsDone => "marcar os cartões como concluídos",
        Key::KanbanEditAddLane => "adicionar a coluna",
        Key::KanbanEditRenameLane => "renomear a coluna",
        Key::KanbanEditClearLimit => "limpar o limite",
        Key::KanbanEditSetLimit => "definir o limite",
        Key::KanbanEditDeleteLane => "excluir a coluna",
        Key::KanbanEditChangeDoneLane => "alterar a coluna de concluídos",
        Key::KanbanEditSortLane => "classificar a coluna",
        Key::KanbanEditCollapseLane => "recolher a coluna",
        Key::KanbanEditMoveCard => "mover o cartão",
        Key::KanbanEditChangeDate => "alterar a data",
        Key::KanbanEditChangeTime => "alterar a hora",
        Key::KanbanEditClearDate => "limpar a data",
        Key::KanbanEditClearTime => "limpar a hora",
        Key::KanbanEditChangeBoardSetting => "alterar a configuração do quadro",
        Key::KanbanEditResetBoardSetting => "redefinir a configuração do quadro",
        Key::KanbanEditCopyCardLink => "copiar o link do cartão",
        Key::KanbanEditMakeNoteFromCard => "criar uma nota a partir do cartão",
        Key::KanbanEditArchiveCard => "arquivar o cartão",
        Key::KanbanEditRestoreCard => "restaurar o cartão arquivado",
        Key::KanbanEditDeleteArchivedCard => "excluir o cartão arquivado",
        Key::KanbanStatusLaneRefused => "a coluna em edição foi recusada",
        Key::KanbanStatusCardRefused => "o cartão em edição foi recusado",
        Key::KanbanStatusNotInsideVault => "o kanban não está dentro do cofre aberto",
        Key::KanbanStatusNoteGone => "a nota não está mais no cofre",
        Key::KanbanStatusFileUnchecked => "não foi possível verificar o arquivo",
        Key::KanbanStatusFileRemoved => "o arquivo foi removido",
        Key::KanbanStatusFileChanged => "o arquivo mudou no disco",
        Key::KanbanTimeInvalid => {
            "Um horário precisa de uma hora entre 0 e 23 e um minuto entre 0 e 59"
        }
        Key::KanbanLaneLimitInvalid => "Um limite de cartões é um número inteiro",
        Key::VaultEmptyFolderName => "nome de pasta vazio",
        Key::VaultCannotRenameRoot => "não é possível renomear a raiz",
        Key::VaultCannotDeleteRoot => "não é possível excluir a raiz",
        Key::VaultDestinationExists => "o destino já existe",
        Key::BoardParseNotObject => "um quadro deve ser um objeto JSON",
        Key::BoardParseNotExcalidraw => {
            "não é uma cena do Excalidraw (o tipo não é \"excalidraw\")"
        }
        Key::BoardParseVersionNumber => "a versão da cena deve ser um número inteiro",
        Key::BoardParseSourceString => "a origem da cena deve ser uma string",
        Key::BoardParseElementsArray => "os elementos da cena devem ser um array",
        Key::BoardStatusUnreadable => "não foi possível ler o quadro, então ele não é gravado",
        Key::BoardStatusOtherVault => "o quadro pertence a outro cofre",
        Key::BoardStatusInsideVault => "o quadro não está dentro do cofre aberto",
        Key::KanbanEditMoveLane => "mover a coluna",
        Key::AutostartPathNotUtf8 => "o caminho do executável não é UTF-8",
        Key::AutostartPathLineBreak => "o caminho do executável contém uma quebra de linha",
        Key::NoteNoLongerIndexed => "a nota não está mais indexada",
        Key::TrashEmpty => "A lixeira está vazia",
        Key::CoreBoardNameEmpty => "não pode ficar vazio",
        Key::CoreBoardNameSeparators => "não pode conter / nem \\",
        Key::CoreBoardNameHidden => "não pode começar com um ponto",
        Key::CoreBoardNameForbidden => "não pode conter : * ? \" < > | nem caracteres de controle",
        Key::CoreBoardNameTrailingDot => "não pode terminar com ponto",
        Key::CoreBoardNameReserved => "não pode ser um nome de dispositivo reservado",
        Key::MenuLockNote => "Bloquear nota…",
        Key::MenuUnlockNote => "Desbloquear nota…",
        Key::LockNoteTitle => "Bloquear nota",
        Key::UnlockNoteTitle => "Desbloquear nota",
        Key::LockPassword => "Senha",
        Key::LockConfirmPassword => "Confirmar senha",
        Key::LockLostPasswordWarning => {
            "Não há redefinição de senha, chave de recuperação nem conta Muninn. Se você perder \
             esta senha, a nota será perdida. Backups e o histórico de sincronização anteriores \
             ainda podem conter o texto não criptografado."
        }
        Key::LockSubmit => "Bloquear",
        Key::UnlockSubmit => "Desbloquear",
        Key::LockPasswordMismatch => "As senhas não coincidem.",
        Key::LockPasswordEmpty => "Digite uma senha.",
        Key::LockedNoteHeading => "Esta nota está bloqueada",
        Key::LockedNoteBody => "Desbloqueie-a com a senha para lê-la ou editá-la.",
        Key::LockedNoteRecoveryOff => {
            "A recuperação de falhas fica desativada para uma nota bloqueada; edições não salvas \
             dependem do salvamento automático."
        }
        Key::LockedNoteBadge => "Nota bloqueada",
        Key::UnlockWrongPassword => "Essa senha não abriu a nota.",
        Key::UnlockUnsupportedVersion => {
            "Esta nota foi bloqueada por uma versão mais recente do Muninn."
        }
        Key::UnlockMalformed => "Esta nota bloqueada está danificada.",
        Key::UnlockWrongNote => "Esta nota bloqueada pertence a outro nome de arquivo.",
        Key::UnlockRollback => "Esta nota é mais antiga que a última versão vista pelo Muninn.",
        Key::UnlockFailed => "Não foi possível desbloquear a nota.",
        Key::LockRefusedSave => "Esta nota está bloqueada. Desbloqueie-a para manter suas edições.",
        Key::LockRefusedRename => "Desbloqueie esta nota antes de renomeá-la ou movê-la.",
        Key::LockRefusedFolderRename => {
            "Desbloqueie ou remova as notas bloqueadas desta pasta antes de renomeá-la."
        }
        Key::LockConflictSaveCopy => {
            "Não é possível salvar uma cópia de uma nota bloqueada. Desbloqueie-a primeiro."
        }
        Key::HelpGroupLock => "Notas bloqueadas",
        Key::HelpLockLock => "Bloquear nota: adicione uma senha; o arquivo se torna texto cifrado.",
        Key::HelpLockUnlock => "Desbloquear nota: digite a senha para esta sessão.",
        Key::HelpLockLost => {
            "Não há redefinição de senha nem chave de recuperação. Uma senha perdida perde a nota."
        }
        Key::HelpLockRecovery => {
            "A recuperação de falhas fica desativada para notas bloqueadas; o salvamento \
             automático continua gravando o envelope."
        }
        Key::HelpLockRename => "Desbloqueie uma nota bloqueada antes de renomeá-la ou movê-la.",
        Key::PaletteActionLockNote => "Bloquear nota",
        Key::PaletteActionUnlockNote => "Desbloquear nota",
        Key::PaletteKeywordsLockNote => "criptografar senha privado proteger",
        Key::PaletteKeywordsUnlockNote => "abrir descriptografar senha",
        Key::WebPersistDenied => {
            "Este navegador não concedeu armazenamento persistente: o cofre funciona, mas pode ser removido sob pressão de armazenamento."
        }
        Key::WebReadOnlySample => {
            "Esta aba somente leitura mostra o exemplo incorporado até a aba com permissão de gravação salvá-lo."
        }
        Key::WebVaultReadOnly => {
            "Somente leitura: outra aba do Muninn detém o bloqueio de escrita deste cofre do navegador."
        }
        Key::WebVaultNoLock => {
            "Somente leitura: este navegador não tem Web Locks, então outra aba poderia sobrescrever esta."
        }
        Key::WebVaultCannotSave => {
            "Este navegador não pode salvar edições porque não tem escrita de arquivos OPFS. Abra o Muninn em um navegador atual ou use o aplicativo para desktop."
        }
        Key::WebExportUnavailable => {
            "A exportação não está disponível enquanto o armazenamento do navegador não for aberto."
        }
        Key::WebExportFailed => "Não foi possível exportar o cofre.",
        Key::WebExportDone => "A exportação do cofre foi baixada.",
        Key::WebImportUnavailable => {
            "A importação não está disponível enquanto o armazenamento do navegador não for aberto."
        }
        Key::WebImportFailed => "Não foi possível importar o cofre.",
        Key::WebImportDone => "A importação do cofre foi concluída.",
        Key::WebImportRefusedDirty => {
            "Importação recusada: salve ou descarte primeiro as alterações não salvas da nota aberta."
        }
        Key::WebImportUnreadable => "Esse arquivo não é um arquivo de cofre do Muninn.",
        Key::WebArchiveFileType => "Arquivo ZIP",
        Key::VaultExportDialogTitle => "Salvar o arquivo do cofre",
        Key::VaultImportDialogTitle => "Abrir um arquivo de cofre",
        Key::VaultExportDone => "Arquivo do cofre salvo.",
        Key::SettingsOcrTitle => "Reconhecer texto em imagens",
        Key::SettingsOcrCaption => {
            "Lê o texto impresso dos anexos de imagem neste dispositivo e permite que importações de PDF digitalizados salvem o texto reconhecido como uma nota neste cofre. Desligado por padrão. O texto OCR das imagens fica nos dados locais do aplicativo, não no cofre."
        }
        Key::SettingsOcrToggle => "Reconhecer texto em imagens",
        Key::SettingsOcrNotSetUp => "O OCR não está configurado. Baixe os modelos para começar.",
        Key::SettingsOcrDownload => "Baixar modelos de OCR",
        Key::SettingsOcrDownloading => "Baixando modelos de OCR…",
        Key::SettingsOcrDownloadDone => "Modelos de OCR baixados.",
        Key::SettingsOcrClear => "Limpar texto reconhecido",
        Key::SettingsOcrCacheCleared => "Texto reconhecido limpo.",
        Key::SettingsOcrProgress => "Reconhecendo texto em imagens…",
        Key::SettingsOcrBatteryPaused => {
            "O OCR espera o telefone carregar e a bateria chegar a pelo menos 20%."
        }
        Key::SettingsOcrRecognizeNow => "Reconhecer agora",
        Key::SettingsOcrPaused => "OCR pausado enquanto você digita.",
        Key::SettingsOcrLicense => {
            "Modelos de OCR de Robert Knight (ocrs), licença CC BY-SA 4.0. https://creativecommons.org/licenses/by-sa/4.0/"
        }
        Key::SearchFoundInImages => "Encontrado em imagens",
        Key::ImportNeedsOcrHint => {
            "Ative Reconhecer texto em imagens em Configurações para ler as páginas digitalizadas como uma nota neste cofre."
        }
        Key::ImportOcrProgress => "Lendo páginas digitalizadas…",
        Key::ImportOcrCancelled => "Importação cancelada.",
        Key::PreviewImageMissing => "Imagem ausente",
        Key::PreviewImageBroken => "Imagem inválida",
        Key::ErrorSaveNoteBeforeImport => "Salve ou resolva a nota atual antes de importar",
        Key::SearchOpenImageResult => "Abrir resultado em imagem",
        Key::TrashEmptyConfirm => {
            "Excluir permanentemente tudo da lixeira? Isso não pode ser desfeito."
        }
        Key::SettingsVaultsBackupTitle => "Backup do cofre",
        Key::SettingsVaultsBackupCaption => {
            "Salve uma cópia deste cofre ou restaure uma. A importação é recusada enquanto a nota aberta tiver alterações não salvas."
        }
        Key::PaletteActionOpenDailyNote => "Abrir a nota de hoje",
        Key::PaletteActionNewFromTemplate => "Nova nota a partir de modelo…",
        Key::PaletteActionTogglePin => "Fixar ou desfixar nota",
        Key::PaletteActionToggleSidebar => "Alternar barra lateral",
        Key::PaletteActionOpenHelp => "Abrir ajuda",
        Key::PaletteActionOpenSettingsVaults => "Abrir a aba Cofres",
        Key::PaletteActionOpenSettingsEditor => "Abrir a aba Editor",
        Key::PaletteActionOpenSettingsAppearance => "Abrir a aba Aparência",
        Key::PaletteActionCopyNoteAsMarkdown => "Copiar nota como Markdown",
        Key::PaletteHintDaily => "Diária",
        Key::PaletteHintTemplates => "Modelos",
        Key::PaletteHintPin => "Favoritos",
        Key::PaletteHintAppearance => "Aparência",
        Key::PaletteHintEditor => "Edição",
        Key::PaletteHintCopy => "Copiar",
        Key::PaletteHintSidebar => "Barra lateral",
        Key::PaletteKeywordsOpenDailyNote => "hoje diária diário abrir",
        Key::PaletteKeywordsNewFromTemplate => "modelo nova nota criar a partir",
        Key::PaletteKeywordsTogglePin => "fixar desafixar favorito marcador",
        Key::PaletteKeywordsToggleSidebar => "barra lateral mostrar ocultar alternar lista notas",
        Key::PaletteKeywordsOpenHelp => "ajuda atalhos teclas",
        Key::PaletteKeywordsOpenSettingsVaults => "cofres pasta alternar opções preferências",
        Key::PaletteKeywordsOpenSettingsEditor => {
            "editor modelo salvamento automático opções preferências"
        }
        Key::PaletteKeywordsOpenSettingsAppearance => {
            "aparência tema idioma densidade opções preferências"
        }
        Key::PaletteKeywordsCopyNoteAsMarkdown => "copiar nota markdown área de transferência",
        Key::PaletteSectionTemplates => "Modelos",
        Key::TemplatePickerTitle => "Escolher modelo para nova nota",
        Key::TemplatePickerEmpty => "Nenhum modelo nesta pasta",
        Key::StatusNoteCopied => "Nota copiada como Markdown",
        Key::StatusReadingTime => "min de leitura",
        Key::SidebarPinned => "FIXADAS",
        Key::MenuPinNote => "Fixar nota",
        Key::MenuUnpinNote => "Desafixar nota",
        Key::PaletteActionExportNoteMarkdown => "Exportar nota como Markdown…",
        Key::PaletteActionExportNoteHtml => "Exportar nota como HTML…",
        Key::PaletteKeywordsExportNoteMarkdown => "exportar nota markdown salvar arquivo baixar",
        Key::PaletteKeywordsExportNoteHtml => "exportar nota html página web salvar arquivo",
        Key::PaletteHintExportMarkdown => "Arquivo Markdown",
        Key::PaletteHintExportHtml => "Arquivo HTML",
        Key::ExportDialogTitleMarkdown => "Exportar a nota como Markdown",
        Key::ExportDialogTitleHtml => "Exportar a nota como HTML",
        Key::ExportFilterMarkdown => "Arquivos Markdown",
        Key::ExportFilterHtml => "Páginas HTML",
        Key::ExportFallbackTitle => "Sem título",
        Key::StatusNoteExportedMarkdown => "Nota exportada como Markdown",
        Key::StatusNoteExportedHtml => "Nota exportada como HTML",
        Key::ErrorExportNote => "Não foi possível exportar a nota.",
        Key::ErrorExportLocked => {
            "Desbloqueie a nota antes de exportar; notas bloqueadas continuam criptografadas."
        }
        Key::ErrorExportNoNote => "Abra uma nota em Edição ou Leitura para exportar.",
        Key::ErrorSaveNoteBeforeExport => "Salve ou resolva a nota atual antes de exportar",
        Key::PaletteActionOpenTrash => "Abrir lixeira",
        Key::PaletteKeywordsOpenTrash => "lixeira excluídas restaurar recuperar notas apagadas",
        Key::TrashSubtitle => "Restaure notas excluídas ou remova-as definitivamente.",
        Key::TrashEmptyHint => {
            "As notas excluídas aparecem aqui até você restaurá-las ou esvaziar a lixeira."
        }
        Key::TrashRestore => "Restaurar",
        Key::TrashRestoreAll => "Restaurar tudo",
        Key::TrashDeletedLabel => "Excluída",
        Key::StatusTrashRestored => "Nota restaurada da lixeira",
        Key::StatusTrashRestoredAll => "Todos os arquivos da lixeira foram restaurados",
        Key::ErrorSaveNoteBeforeTrashRestore => {
            "Salve ou resolva a nota atual antes de restaurar da lixeira"
        }
        Key::PreviewOutline => "ESTRUTURA",
        Key::PreviewOutlineToggle => "Mostrar ou ocultar estrutura",
        Key::PropertiesEditButton => "Editar",
        Key::PropertiesTitle => "Editar propriedades",
        Key::PropertiesKey => "Chave da propriedade",
        Key::PropertiesValue => "Valor da propriedade",
        Key::PropertiesRemove => "Remover",
        Key::PropertiesRestore => "Restaurar",
        Key::PropertiesRemoved => "Será removida",
        Key::PropertiesAdd => "Adicionar propriedade",
        Key::PropertiesEmpty => "Ainda não há propriedades. Adicione uma abaixo.",
        Key::PropertiesUnsupportedReadOnly => {
            "Formas YAML não suportadas ficam somente leitura e são preservadas como escritas."
        }
        Key::PropertiesErrorNoNote => {
            "Abra uma nota em Edição ou Leitura para editar suas propriedades."
        }
        Key::PropertiesErrorLocked => "Propriedades não podem ser editadas em uma nota bloqueada.",
        Key::PropertiesErrorInvalidKey => {
            "Chaves de propriedade não podem ficar vazias nem conter espaços, dois-pontos ou indicadores YAML."
        }
        Key::PropertiesErrorDuplicateKey => "Essa chave de propriedade já aparece mais de uma vez.",
        Key::PropertiesErrorUnsupportedShape => {
            "Esta propriedade tem uma forma YAML aninhada ou não suportada e não pode ser editada."
        }
        Key::PropertiesErrorConflict => {
            "A nota mudou no disco. Resolva o conflito antes de salvar propriedades."
        }
        Key::PropertiesErrorSync => {
            "Aguarde a sincronização terminar antes de salvar propriedades."
        }
        Key::PropertiesErrorSaveFailed => "Não foi possível salvar a nota.",
        Key::PaletteActionEditProperties => "Editar propriedades",
        Key::PaletteHintEditProperties => "Propriedades",
        Key::PaletteKeywordsEditProperties => {
            "propriedades frontmatter metadados campos yaml editar"
        }
        Key::HistoryTitle => "Histórico de versões",
        Key::HistorySubtitle => {
            "As versões salvas ficam fora do cofre. Restaurar grava a versão escolhida de volta e antes salva uma cópia da atual."
        }
        Key::HistoryEmpty => "Ainda não há versões salvas desta nota",
        Key::HistoryEmptyHint => {
            "Uma versão é salva antes de uma nota ser sobrescrita, restaurada ou excluída."
        }
        Key::HistoryRefresh => "Atualizar",
        Key::HistoryRestore => "Restaurar",
        Key::HistoryLockedHint => {
            "Notas bloqueadas guardam apenas envelopes criptografados. Restaurar uma nota bloqueada é recusado aqui."
        }
        Key::HistoryUnavailable => {
            "O histórico de versões está indisponível porque nenhum armazenamento de estado está registrado"
        }
        Key::HistoryNoNote => "Abra uma nota para ver seu histórico de versões",
        Key::HistoryRestoreLocked => {
            "Notas bloqueadas não podem ser restauradas do histórico de versões aqui"
        }
        Key::HistoryRestoreMissing => "Essa versão salva não está mais disponível",
        Key::HistoryRestoreInvalid => "Essa versão salva não é uma nota de texto válida",
        Key::HistoryRestoreConflict => "A nota mudou no disco antes de poder ser restaurada",
        Key::HistoryRestoreFailed => "Não foi possível restaurar essa versão",
        Key::HistoryRestored => "Nota restaurada do histórico de versões",
        Key::HistoryCleanupDone => "O histórico de versões em texto simples restante foi removido",
        Key::LockHistoryCleanupFailed => {
            "A nota está bloqueada, mas não foi possível remover seu histórico de versões em texto simples. Tente novamente a limpeza do histórico pela paleta de comandos; se continuar falhando, permita que o Muninn grave na pasta de histórico do estado (Linux: $XDG_STATE_HOME/muninn/history, normalmente ~/.local/state/muninn/history) ou, na web, limpe os dados do site do Muninn."
        }
        Key::ErrorSaveNoteBeforeHistoryRestore => {
            "Salve ou resolva a nota atual antes de restaurar uma versão salva"
        }
        Key::MenuVersionHistory => "Histórico de versões",
        Key::PaletteActionOpenHistory => "Abrir histórico de versões",
        Key::PaletteHintHistory => "Histórico",
        Key::PaletteKeywordsHistory => {
            "histórico versões instantâneos restaurar revisões anteriores desfazer"
        }
        Key::PaletteActionRetryHistoryCleanup => "Tentar novamente a limpeza do histórico",
        Key::PaletteKeywordsRetryHistoryCleanup => {
            "limpeza texto simples histórico bloqueada remover tentar novamente"
        }
    }
}
