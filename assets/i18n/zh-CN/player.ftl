# queue panel
queue-title = 播放队列
queue-history = 历史记录
queue-now-playing = 正在播放
queue-from = 来自
queue-from-radio = { $name } 电台
queue-next-in-queue = 队列中的下一首
queue-up-next = 接下来播放
queue-reset = 重置
queue-clear = 清空
queue-added-by = 由 { $name } 添加
queue-empty = 播放队列为空
queue-similar = 相似歌曲
queue-radio = 自动播放相似歌曲
queue-recommended = 由智能随机播放推荐
queue-return-playing = 返回正在播放

# player bar
player-nothing-playing = 未播放
player-shuffle = 随机播放
player-repeat = 循环
player-repeat-all = 全部循环
player-repeat-one = 单曲循环
player-mute = 静音
player-unmute = 取消静音
player-previous = 上一首
player-next = 下一首
player-previous-station = 上一个电台
player-next-station = 下一个电台
player-fullscreen = 全屏
player-fullscreen-leave = 退出全屏
player-time-left = -{ $time }
player-time-left-spoken = 剩余 { $time }
devices-this-computer = 这台电脑
devices-connecting = 正在连接…
devices-jam-join = 加入一起听…
devices-jam-join-title = 加入一起听
devices-jam-join-detail = 粘贴朋友分享给你的链接
devices-jam-link-hint = 一起听链接
devices-jam-start = 发起一起听
devices-jam-copy = 复制一起听链接
devices-jam-code-menu = 显示二维码
devices-jam-code-title = 扫码加入 { $host } 的一起听
devices-jam-code-title-anonymous = 扫码加入一起听
devices-jam-code-close = 关闭
devices-jam-leave = 离开一起听
devices-jam-end = 结束一起听
devices-jam-host = 主持人
devices-jam-you = 你
devices-jam-remove = 移除
devices-jam-people = { $count ->
    [one] 这个一起听里有 { $count } 人
   *[other] 这个一起听里有 { $count } 人
    }
devices-jam-remove-member = 移除 { $name }
devices-jam-invite-title = 加入 { $host } 的一起听？
devices-jam-invite-title-anonymous = 加入这个一起听？
devices-jam-invite-detail = { $count ->
    [one] 已有 { $count } 人在这个一起听中。
   *[other] 已有 { $count } 人在这个一起听中。
}
devices-jam-invite-join = 加入
player-sessions = 会话
devices-spotify-jams = Spotify Jam
devices-session-start = 发起会话
devices-session-join = 加入会话…
devices-session-join-title = 加入会话
devices-session-join-detail = 输入朋友分享给你的代码
devices-session-join-confirm = 加入
devices-session-code = 会话代码
devices-session-code-menu = 显示会话代码
devices-session-code-title = 你的会话代码
devices-session-code-detail = 任何已登录 { $provider } 的人都能用这个代码加入
devices-session-code-close = 完成
devices-session-copy = 复制代码
devices-session-leave = 离开会话
devices-session-end = 结束会话
devices-session-reconnecting = 正在重新连接…
devices-session-people = { $count ->
    [one] 这个会话里有 { $count } 人
   *[other] 这个会话里有 { $count } 人
    }
fullscreen-artwork = 封面
fullscreen-panels = 正在播放视图

# play button
play-pause = 暂停
play-stop = 停止
play-resume = 继续播放
signal-path-codec-alac = ALAC
signal-path-codec-pcm = PCM
signal-path-codec-other = 其他编码

# lyrics
lyrics-title = 歌词
lyrics-copy = 复制歌词
lyrics-idle = 播放一些内容以查看歌词
lyrics-loading = 正在查找歌词…
lyrics-missing = 抱歉，未找到歌词！
lyrics-instrumental = 这首歌是纯音乐
lyrics-failed = 无法连接到歌词服务
lyrics-follow = 重新跟随歌曲
lyrics-source = 歌词来自 { $source }
lyrics-source-local = 歌词来自本地文件
lyrics-writers = 由 { $writers } 创作
lyrics-instrumental-break = 间奏
lyrics-submitter = 由 { $name } 提交

player-session-looking = 正在你的服务中查找 { $name }
player-session-held = 等待会话切换到 { $name } 的下一首
devices-session-code-detail-any = 任何人都可以使用此代码加入，无论使用哪种音乐服务

# comments
comments-title = 评论
comments-nothing = 播放一首歌，看看听众们怎么说
comments-unsupported = 该歌曲所属服务不支持评论
comments-failed = 无法加载评论
comments-empty = 这首歌还没有评论
comments-closed = 此歌曲已关闭评论
comments-loading = 正在加载更多评论…
comments-row = { $name }：{ $text }
comments-row-at = { $name } 在 { $time }：{ $text }
comments-play-from = 从 { $time } 开始播放
comments-reply = 回复
comments-delete = 删除
comments-artist = 歌手
comments-liked-by = { $name } 点赞了
comments-replies = { $count ->
    [one] { $count } 条回复
   *[other] { $count } 条回复
    }
comments-replies-hide = 收起回复
comments-replies-more = 更多回复
comments-read-more = 展开全文
comments-loading-replies = 正在加载回复…
comments-like = 点赞
comments-unlike = 取消点赞
comments-likes = { $count ->
    [one] { $count } 个赞
   *[other] { $count } 个赞
    }
comments-count = { $count ->
    [one] { $count } 条评论
   *[other] { $count } 条评论
    }
comments-reposts = { $count ->
    [one] { $count } 次转发
   *[other] { $count } 次转发
    }
comments-repost = 转发
comments-unrepost = 取消转发
comments-count-thousands = { $value }K
comments-count-millions = { $value }M
comments-write-hint = 写评论
comments-reply-hint = 写回复
comments-replying = 回复 { $name }
comments-reply-cancel = 取消回复
comments-send = 发送
comments-post-failed = 无法发表评论
comments-age-minutes = { $count ->
    [one] 1 分钟前
   *[other] { $count } 分钟前
    }
comments-age-hours = { $count ->
    [one] 1 小时前
   *[other] { $count } 小时前
    }
comments-age-days = { $count ->
    [one] 1 天前
   *[other] { $count } 天前
    }
comments-age-weeks = { $count ->
    [one] 1 周前
   *[other] { $count } 周前
    }
comments-age-months = { $count ->
    [one] 1 个月前
   *[other] { $count } 个月前
    }
comments-age-years = { $count ->
    [one] 1 年前
   *[other] { $count } 年前
    }
likers-one = { $first } 喜欢过
likers-two = { $first } 和 { $second } 喜欢过
likers-more = { $first }、{ $second } 以及你关注的另外 { $others ->
    [one] 1 人
   *[other] { $others } 人
    }喜欢过
