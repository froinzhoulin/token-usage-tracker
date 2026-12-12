import GroupsCard from './GroupsCard'
import RoutesCard from './RoutesCard'

/**
 * 路由与路由组（合并视图）。
 *
 * 两者都是「一个模型名 → 落到哪个供应商」的映射，只是入口不同：路由组是给 Agent
 * 的具名入口（group/<slug>，自带主备顺序），路由规则是按模型名 / 路径做的通配匹配。
 * 放在同一页里对照着配，不必在两个入口之间来回跳。
 *
 * 两张卡片各自持有自己的表单状态：子视图保持挂载，切到别处再回来不会丢输入。
 */
export default function RoutingSection() {
  return (
    <div className="gw-stack">
      <RoutesCard />
      <GroupsCard />
    </div>
  )
}
