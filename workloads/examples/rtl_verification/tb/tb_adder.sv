module tb_adder;
    reg  [3:0] a;
    reg  [3:0] b;
    wire [4:0] sum;

    simple_adder dut (.a(a), .b(b), .sum(sum));

    task automatic check(input [4:0] expected);
        begin
            #1;
            if (sum !== expected) begin
                $display("FAIL a=%0d b=%0d expected=%0d actual=%0d", a, b, expected, sum);
                $fatal(1, "adder mismatch");
            end
        end
    endtask

    initial begin
        a = 4'd0;  b = 4'd0;  check(5'd0);
        a = 4'd1;  b = 4'd2;  check(5'd3);
        a = 4'd7;  b = 4'd8;  check(5'd15);
        a = 4'd15; b = 4'd1;  check(5'd16);
        a = 4'd15; b = 4'd15; check(5'd30);
        $display("SIMULATION_PASS: 5 vectors");
        $finish;
    end
endmodule
