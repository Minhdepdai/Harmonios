/* Native Mach behavior oracle; uses only ports allocated by this process. */
#include <mach/mach.h>
#include <mach/notify.h>
#include <assert.h>
#include <stdio.h>

int main(void)
{
    mach_port_t task = mach_task_self(), receive, alias;
    mach_msg_type_name_t type;
    mach_port_type_t rights;
    assert(mach_port_allocate(task, MACH_PORT_RIGHT_RECEIVE, &receive) == 0);
    assert(mach_port_extract_right(task, receive, MACH_MSG_TYPE_MAKE_SEND_ONCE, &alias, &type) == 0);
    assert(alias != receive && type == MACH_MSG_TYPE_PORT_SEND_ONCE);
    assert(mach_port_type(task, alias, &rights) == 0 && rights == MACH_PORT_TYPE_SEND_ONCE);
    mach_msg_header_t message = {0};
    message.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0);
    message.msgh_size = sizeof(message);
    message.msgh_remote_port = alias;
    message.msgh_id = 123;
    assert(mach_msg(&message, MACH_SEND_MSG, sizeof(message), 0, 0, 0, 0) == 0);
    mach_msg_return_t twice = mach_msg(&message, MACH_SEND_MSG, sizeof(message), 0, 0, 0, 0);
    assert(twice == MACH_SEND_INVALID_DEST);
    struct { mach_msg_header_t head; mach_msg_max_trailer_t trailer; } out = {0};
    assert(mach_msg(&out.head, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof(out), receive, 0, 0) == 0);
    assert(out.head.msgh_local_port == receive && out.head.msgh_id == 123);
    assert(out.head.msgh_bits == MACH_MSGH_BITS(0, MACH_MSG_TYPE_PORT_SEND_ONCE));
    unsigned received_bits = out.head.msgh_bits;
    assert(mach_port_extract_right(task, receive, MACH_MSG_TYPE_MAKE_SEND_ONCE, &alias, &type) == 0);
    assert(mach_port_deallocate(task, alias) == 0);
    assert(mach_msg(&out.head, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof(out), receive, 0, 0) == 0);
    assert(out.head.msgh_id == MACH_NOTIFY_SEND_ONCE && out.head.msgh_size == 24);
    assert(out.head.msgh_bits == MACH_MSGH_BITS(0, MACH_MSG_TYPE_PORT_SEND_ONCE));
    assert(mach_port_extract_right(task, receive, MACH_MSG_TYPE_MAKE_SEND_ONCE, &alias, &type) == 0);
    assert(mach_port_mod_refs(task, receive, MACH_PORT_RIGHT_RECEIVE, -1) == 0);
    assert(mach_port_type(task, alias, &rights) == 0 && rights == MACH_PORT_TYPE_DEAD_NAME);
    assert(mach_port_deallocate(task, alias) == 0);
    printf("{\"aliasDistinct\":true,\"type\":%u,\"secondSendError\":%u,"
           "\"receivedBits\":%u,\"dropNotificationID\":%u,\"dropNotificationSize\":24,"
           "\"deadTargetRights\":%u}\n", type, twice, received_bits, MACH_NOTIFY_SEND_ONCE, rights);
}
