/** Every frame the server can send on a session's socket. */
import type { WSAuthRequired, WSAvailableModels, WSCitation, WSCompactionDone, WSCompactionProgress, WSCompactionStatus, WSContainerSetup, WSContainerSetupDone, WSContext, WSCost, WSEnhanceDone, WSEnv, WSError, WSExternalOpen, WSLive, WSLoginRequired, WSMessageDelta, WSRemoteRefusal, WSRouted, WSSearchResult, WSSlashCommands, WSStatus, WSSubagentEnd, WSSubagentProgress, WSSubagentStart, WSThinking, WSToolEnd, WSToolStart, WSToolUpdate, WSTranscriptImported, WSTurnStats, WSUsage } from "./ws-stream";
import type { WSCommandAccepted, WSCommandRejected, WSInitMessage, WSPromptResolved, WSResync, WSRuntimeState, WSSendCancelled, WSSubscriptionEnded } from "./ws-runtime";
import type { WSAgentContextInjected, WSAgentMessageInjected, WSAgentReport, WSAgentRestarted, WSAgentResultsInjected, WSAgentStopped, WSDispatchAck, WSDispatchIncoming, WSDispatchPermissionRequest, WSDispatchPermissionResolved, WSDispatchProgress, WSDispatchResult, WSDispatchStream, WSSpawnForm } from "./ws-fleet";
import type { WSAgenticPermissionRequest, WSAskUserQuestion, WSCursorAskQuestion, WSCursorCreatePlan, WSPermissionRequest } from "./ws-prompts";

export type WSServerMessage =
  | WSEnv
  | WSTurnStats
  | WSLive
  | WSContext
  | WSRouted
  | WSUsage
  | WSInitMessage
  | WSResync
  | WSCommandAccepted
  | WSCommandRejected
  | WSSendCancelled
  | WSPromptResolved
  | WSRuntimeState
  | WSSubscriptionEnded
  | WSMessageDelta
  | WSThinking
  | WSToolStart
  | WSToolUpdate
  | WSToolEnd
  | WSSubagentStart
  | WSSubagentProgress
  | WSSubagentEnd
  | WSCost
  | WSStatus
  | WSError
  | WSDispatchAck
  | WSDispatchResult
  | WSDispatchIncoming
  | WSAgentContextInjected
  | WSAgentResultsInjected
  | WSAgentMessageInjected
  | WSDispatchStream
  | WSDispatchProgress
  | WSPermissionRequest
  | WSAgenticPermissionRequest
  | WSDispatchPermissionRequest
  | WSDispatchPermissionResolved
  | WSAgentReport
  | WSAgentStopped
  | WSAgentRestarted
  | WSEnhanceDone
  | WSCompactionStatus
  | WSContainerSetup
  | WSContainerSetupDone
  | WSCompactionProgress
  | WSCompactionDone
  | WSCitation
  | WSSearchResult
  | WSAvailableModels
  | WSSlashCommands
  | WSCursorAskQuestion
  | WSAskUserQuestion
  | WSCursorCreatePlan
  | WSAuthRequired
  | WSLoginRequired
  | WSRemoteRefusal
  | WSExternalOpen
  | WSTranscriptImported
  | WSSpawnForm;
