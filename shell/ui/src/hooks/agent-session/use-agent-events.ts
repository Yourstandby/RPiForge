"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { AgentEventsManager, type AgentEvent, type ConnectionStatus } from "./agent-events-manager";
import type { NeedsTrustPayload } from "@/lib/trust-types";

export type { AgentEvent, ConnectionStatus };

interface UseAgentEventsOptions {
  agentRunning: boolean;
  /**
   * 事件流被 trust 闸门挡回来（409）时的回调：EventSource 读不到响应体，
   * 不接这个回调，界面就只会一直「断流重连」，没有任何信任提示。
   */
  onNeedsTrust?: (payload: NeedsTrustPayload) => void;
}

export function useAgentEvents({ agentRunning, onNeedsTrust }: UseAgentEventsOptions) {
  const managerRef = useRef<AgentEventsManager | null>(null);
  const handleAgentEventRef = useRef<((event: AgentEvent) => void) | null>(null);
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus>("disconnected");
  const [reconnectAttempts, setReconnectAttempts] = useState(0);
  // 用 ref 中转：handler 在挂载时注册一次，回调里要读到的永远是最新闭包。
  const onNeedsTrustRef = useRef(onNeedsTrust);
  useEffect(() => {
    onNeedsTrustRef.current = onNeedsTrust;
  }, [onNeedsTrust]);

  if (!managerRef.current) {
    managerRef.current = new AgentEventsManager();
  }

  useEffect(() => {
    managerRef.current?.setAgentRunning(agentRunning);
  }, [agentRunning]);

  useEffect(() => {
    const manager = managerRef.current;
    if (!manager) return;
    manager.setEventHandler((event) => {
      handleAgentEventRef.current?.(event);
    });
    manager.setStatusChangeHandler((status, attempts) => {
      setConnectionStatus(status);
      setReconnectAttempts(attempts);
    });
    manager.setNeedsTrustHandler((payload) => {
      onNeedsTrustRef.current?.(payload);
    });
    return () => {
      manager.setStatusChangeHandler(null);
      manager.cleanup();
    };
  }, []);

  const connectEvents = useCallback((sid: string) => {
    // expectRunning=true: connect may fire before the [agentRunning] effect
    // reaches the manager (see handleSend ordering); express intent now so an
    // early SSE onerror reconnects instead of leaving the UI stuck on Waiting.
    managerRef.current?.connect(sid, true, true);
  }, []);

  /** 手动重连（断流提示里的「立即重连」）。host 会从最后投递的序号续发。 */
  const reconnectEvents = useCallback(() => {
    managerRef.current?.retryNow();
  }, []);

  /** 读实时时间戳的取值器：不走 state，避免每个 token 都触发一次渲染。 */
  const getLastAgentEventAt = useCallback(() => {
    return managerRef.current?.getLastEventAt() ?? 0;
  }, []);

  /** 真实增量时间戳（不含 connect/retryNow 的重连簿记），卡死自愈用。 */
  const getLastRealAgentEventAt = useCallback(() => {
    return managerRef.current?.getLastRealEventAt() ?? 0;
  }, []);

  return {
    handleAgentEventRef,
    connectEvents,
    reconnectEvents,
    getLastAgentEventAt,
    getLastRealAgentEventAt,
    connectionStatus,
    reconnectAttempts,
  };
}
