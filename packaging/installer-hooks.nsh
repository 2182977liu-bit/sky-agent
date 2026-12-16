; 卸载钩子：连用户数据一起清掉，不留后台残留。
; 进程残留由 Job Object（KILL_ON_JOB_CLOSE）在 app 退出/被杀时系统级清掉；
; 这里清的是磁盘上的设置与日志目录。
!macro customUnInstall
  RMDir /r "$APPDATA\sky-agent"
!macroend
